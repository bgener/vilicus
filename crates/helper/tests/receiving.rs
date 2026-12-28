#![cfg(windows)]
//! GitHub release checks using in-memory assets, test keys and scratch folders.
//! The watcher hand-over is a hook that records what it was given.

#[allow(dead_code)] // each test file uses only part of it
mod common;

use std::{
    fs,
    io::{Cursor, Write},
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

use common::{Next, TIMEOUT, TOKEN, Ws, connect_with_features, next, send, start_with};
use sha2::{Digest, Sha256};
use vilicus_build::{Arch, Build, BuildId, testing::fake_exe};
use vilicus_helper::{
    Hub, HubConfig,
    config::set_auto_update,
    update::{
        CHECK_EVERY, Checked, Checker, MAX_SIZE, Placed, Trigger, UpdateConfig, Wake, record_failed,
    },
};
use vilicus_protocol::{ClientMsg, FEATURE_UPDATE, FailedUpdate, ServerMsg};
use vilicus_release::{WINDOWS, testing as signing};

const RUNNING: &str = "20261125T120000Z-aaaaaaa";
const NEWER: &str = "20261125T130000Z-bbbbbbb";
const OLDER: &str = "20261125T110000Z-ccccccc";

fn id(text: &str) -> BuildId {
    BuildId::parse(text).expect("valid id")
}

fn machine(arch: Arch) -> u16 {
    match arch {
        Arch::Arm64 => 0xAA64,
        Arch::X64 => 0x8664,
    }
}

/// A fake executable that compresses well.
fn exe_bytes(arch: Arch, stamp: &str) -> Vec<u8> {
    let mut bytes = fake_exe(machine(arch), Some(stamp));
    bytes.extend((0..600_000u32).map(|i| (i % 251) as u8));
    bytes
}

fn good(build: &str) -> Vec<u8> {
    exe_bytes(Arch::current(), &format!("{build}|1"))
}

fn sha(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn running(published: bool) -> Option<Build> {
    Some(Build {
        id: id(RUNNING),
        published,
    })
}

/// A setup: a temp dir holding the exe's folder, the failed file and the checked files.
struct Setup {
    dir: tempfile::TempDir,
    checked: mpsc::Receiver<Checked>,
}

impl Setup {
    fn exe(&self) -> PathBuf {
        self.dir.path().join("vilicus.exe")
    }

    /// The update temp files next to the exe.
    fn temp_files(&self) -> Vec<String> {
        temp_files(self.dir.path())
    }
}

fn temp_files(dir: &Path) -> Vec<String> {
    fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with("vilicus-update-"))
        .collect()
}

/// A config for `exe` whose `on_checked` sends into the returned channel.
fn config(
    exe: PathBuf,
    build: Option<Build>,
    failed_file: PathBuf,
) -> (UpdateConfig, mpsc::Receiver<Checked>) {
    let (tx, rx) = mpsc::channel();
    let tx = Mutex::new(tx);
    let mut cfg = UpdateConfig::new(exe, build, Arch::current(), failed_file);
    cfg.keys = signing::keys(1);
    cfg.on_checked = Some(Arc::new(move |checked| {
        tx.lock().unwrap().send(checked).unwrap();
    }));
    (cfg, rx)
}

async fn start(setup_build: Option<Build>) -> (SocketAddr, common::TestHub, Setup) {
    let dir = tempfile::tempdir().unwrap();
    let (cfg, checked) = config(
        dir.path().join("vilicus.exe"),
        setup_build,
        dir.path().join("failed.toml"),
    );
    let setup = Setup { dir, checked };
    let (addr, hub) = start_hub(cfg).await;
    (addr, hub, setup)
}

async fn start_hub(update: UpdateConfig) -> (SocketAddr, common::TestHub) {
    start_with(HubConfig {
        token: TOKEN.into(),
        hostname: "test-host".into(),
        shell: vilicus_helper::shell::default_shell(),
        update: Some(update),
        ..Default::default()
    })
    .await
}

async fn connect(addr: SocketAddr) -> Ws {
    let (ws, features) = connect_with_features(addr, TOKEN, &["projects", FEATURE_UPDATE]).await;
    assert!(!features.iter().any(|f| f == FEATURE_UPDATE));
    ws
}

fn manifest(build: &str, size: u64, sha256: &str) -> String {
    signing::signed(
        &signing::key(1),
        build,
        &[(WINDOWS, Arch::current(), size, sha256)],
    )
}

fn begin(build: &str, bytes: &[u8]) -> ClientMsg {
    ClientMsg::UpdateBegin {
        build: build.into(),
        size: bytes.len() as u64,
        sha256: sha(bytes),
        manifest: Some(manifest(build, bytes.len() as u64, &sha(bytes))),
    }
}

fn zip(name: &str, bytes: &[u8]) -> Vec<u8> {
    let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
    archive
        .start_file(name, zip::write::SimpleFileOptions::default())
        .unwrap();
    archive.write_all(bytes).unwrap();
    archive.finish().unwrap().into_inner()
}

/// One automatic check that really waits.
fn check_release(
    hub: &Hub,
    fetch: impl FnMut(&str, u64) -> anyhow::Result<Vec<u8>>,
) -> anyhow::Result<()> {
    let wait = |timeout| {
        std::thread::sleep(timeout);
        Wake::Timeout
    };
    Checker::new(hub, wait, fetch).check(Trigger::Automatic)
}

/// What a check says when `on_placed` returns, as the tests' does.
const NOT_TAKEN_OVER: &str = "couldn't take over";

/// [`release`] with an installing config: the file is in place and was handed over.
fn install(hub: &Hub, bytes: &[u8]) {
    let e = release(hub, bytes).unwrap_err();
    assert!(e.to_string().contains(NOT_TAKEN_OVER), "{e:#}");
}

fn release(hub: &Hub, bytes: &[u8]) -> anyhow::Result<()> {
    check_release(hub, |name, limit| {
        if name == vilicus_release::FILE_NAME {
            assert_eq!(limit, vilicus_release::MAX_ENVELOPE as u64);
            return Ok(manifest(NEWER, bytes.len() as u64, &sha(bytes)).into_bytes());
        }
        assert_eq!(
            name,
            format!("vilicus-{NEWER}-windows-{}.zip", Arch::current().as_str())
        );
        assert_eq!(limit, MAX_SIZE);
        Ok(zip("vilicus.exe", bytes))
    })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn auth_ok_announces_the_build_without_offering_peer_updates() {
    let (addr, _hub, setup) = start(running(true)).await;
    let mut ws = common::open(addr).await;
    send(
        &mut ws,
        ClientMsg::Auth {
            token: TOKEN.into(),
            protocol: 1,
            client: "tests".into(),
            features: vec![],
        },
    )
    .await;
    let Next::Msg(ServerMsg::AuthOk {
        features,
        build,
        published,
        arch,
        exe,
        failed_update,
        ..
    }) = next(&mut ws, TIMEOUT).await
    else {
        panic!("expected auth_ok");
    };
    assert!(!features.iter().any(|f| f == FEATURE_UPDATE));
    assert!(features.iter().any(|f| f == "projects"));
    assert_eq!(build.as_deref(), Some(RUNNING));
    assert!(published);
    assert_eq!(arch.as_deref(), Some(Arch::current().as_str()));
    assert_eq!(exe.as_deref(), Some(setup.exe().to_str().unwrap()));
    assert_eq!(failed_update, None);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn without_update_config_nothing_is_announced() {
    let (addr, _hub) = start_with(HubConfig {
        token: TOKEN.into(),
        hostname: "test-host".into(),
        ..Default::default()
    })
    .await;
    let (mut ws, features) = connect_with_features(addr, TOKEN, &[FEATURE_UPDATE]).await;
    assert!(!features.iter().any(|f| f == FEATURE_UPDATE));
    let bytes = good(NEWER);
    send(&mut ws, begin(NEWER, &bytes)).await;
    let reply = common::recv_until(
        &mut ws,
        |m| matches!(m, ServerMsg::Error { .. } | ServerMsg::Update { .. }),
        TIMEOUT,
    )
    .await;
    assert!(
        matches!(reply, Some(ServerMsg::Error { .. })),
        "got {reply:?}"
    );
}

#[tokio::test]
async fn even_a_trusted_build_cannot_arrive_over_a_machine_connection() {
    let (addr, _hub, setup) = start(running(true)).await;
    let mut ws = connect(addr).await;
    let bytes = good(NEWER);
    for msg in [
        begin(NEWER, &bytes),
        ClientMsg::UpdatePiece {
            offset: 0,
            data: vec![1],
        },
    ] {
        send(&mut ws, msg).await;
        let reply = common::recv_until(
            &mut ws,
            |m| matches!(m, ServerMsg::Error { .. } | ServerMsg::Update { .. }),
            TIMEOUT,
        )
        .await;
        assert!(matches!(reply, Some(ServerMsg::Error { .. })), "{reply:?}");
    }
    assert!(setup.temp_files().is_empty());
}

#[tokio::test]
async fn development_builds_and_builds_without_keys_never_contact_github() {
    let (_, hub, _setup) = start(None).await;
    check_release(&hub, |_, _| panic!("network request")).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let (mut cfg, _checked) = config(
        dir.path().join("vilicus.exe"),
        running(true),
        dir.path().join("failed.toml"),
    );
    cfg.keys = vilicus_release::Keys::new(vec![]);
    let (_, hub) = start_hub(cfg).await;
    check_release(&hub, |_, _| panic!("network request")).unwrap();
}

#[tokio::test]
async fn only_a_trusted_newer_release_for_this_machine_can_trigger_a_download() {
    let (_, hub, setup) = start(running(true)).await;
    let sha = sha(&good(NEWER));
    let other = match Arch::current() {
        Arch::Arm64 => Arch::X64,
        Arch::X64 => Arch::Arm64,
    };
    for text in [
        "invalid JSON".to_owned(),
        signing::signed(
            &signing::key(2),
            NEWER,
            &[(WINDOWS, Arch::current(), 1, &sha)],
        ),
        signing::signed(&signing::key(1), NEWER, &[(WINDOWS, other, 1, &sha)]),
        signing::signed(
            &signing::key(1),
            NEWER,
            &[("linux", Arch::current(), 1, &sha)],
        ),
        manifest(NEWER, 0, &sha),
        manifest(NEWER, MAX_SIZE + 1, &sha),
    ] {
        check_release(&hub, |name, _| {
            assert_eq!(name, vilicus_release::FILE_NAME);
            Ok(text.as_bytes().to_vec())
        })
        .unwrap_err();
    }
    record_failed(
        &setup.dir.path().join("failed.toml"),
        &FailedUpdate {
            build: NEWER.into(),
            reason: "rolled back".into(),
        },
    )
    .unwrap();
    for build in [OLDER, RUNNING, NEWER] {
        check_release(&hub, |name, _| {
            assert_eq!(name, vilicus_release::FILE_NAME);
            Ok(manifest(build, 1, &sha).into_bytes())
        })
        .unwrap();
    }
    assert!(setup.temp_files().is_empty());
}

#[tokio::test]
async fn download_errors_and_corrupt_archives_leave_no_files_and_can_retry() {
    let (_, hub, setup) = start(running(true)).await;
    let bytes = good(NEWER);
    let text = manifest(NEWER, bytes.len() as u64, &sha(&bytes));
    let mut corrupt = bytes.clone();
    corrupt[500] ^= 1;
    for archive in [
        None,
        Some(vec![1, 2, 3]),
        Some(zip("../vilicus.exe", &bytes)),
        Some(zip("vilicus.exe", &bytes[..500])),
        Some(zip("vilicus.exe", &corrupt)),
    ] {
        check_release(&hub, |name, _| {
            if name == vilicus_release::FILE_NAME {
                return Ok(text.as_bytes().to_vec());
            }
            archive.clone().ok_or_else(|| anyhow::anyhow!("offline"))
        })
        .unwrap_err();
        assert!(setup.temp_files().is_empty());
        assert!(!setup.exe().exists());
    }
    release(&hub, &bytes).unwrap();
    let checked = setup.checked.try_recv().unwrap();
    assert_eq!(checked.build, id(NEWER));
    assert_eq!(checked.manifest, text);
    assert_eq!(fs::read(checked.temp).unwrap(), bytes);
}

#[tokio::test]
async fn a_signed_exe_still_needs_the_expected_build_stamp_and_processor() {
    let (_, hub, setup) = start(running(false)).await;
    let other = match Arch::current() {
        Arch::Arm64 => Arch::X64,
        Arch::X64 => Arch::Arm64,
    };
    for bytes in [
        good(OLDER),
        exe_bytes(Arch::current(), &format!("{NEWER}|0")),
        exe_bytes(other, &format!("{NEWER}|1")),
        vec![1, 2, 3],
    ] {
        release(&hub, &bytes).unwrap_err();
        assert!(setup.temp_files().is_empty());
    }
    assert!(setup.checked.try_recv().is_err());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn failed_update_is_reported_until_a_newer_build_runs() {
    async fn failed_update(
        running: Option<Build>,
        failed: &[FailedUpdate],
    ) -> Option<FailedUpdate> {
        let dir = tempfile::tempdir().unwrap();
        let failed_file = dir.path().join("failed.toml");
        for f in failed {
            record_failed(&failed_file, f).unwrap();
        }
        let (cfg, _checked) = config(dir.path().join("vilicus.exe"), running, failed_file);
        let (addr, _hub) = start_hub(cfg).await;
        let mut ws = common::open(addr).await;
        send(
            &mut ws,
            ClientMsg::Auth {
                token: TOKEN.into(),
                protocol: 1,
                client: "tests".into(),
                features: vec![],
            },
        )
        .await;
        match next(&mut ws, TIMEOUT).await {
            Next::Msg(ServerMsg::AuthOk { failed_update, .. }) => failed_update,
            other => panic!("expected auth_ok, got {other:?}"),
        }
    }
    let entry = |build: &str, reason: &str| FailedUpdate {
        build: build.into(),
        reason: reason.into(),
    };
    let both = [
        entry(OLDER, "old one"),
        entry(NEWER, "did not start"),
        entry("20261125T125000Z-eeeeeee", "middle"),
    ];
    // Newer than the running build: the newest of them.
    assert_eq!(
        failed_update(running(true), &both).await,
        Some(entry(NEWER, "did not start"))
    );
    // Only the older one is newer than a still older running build.
    assert_eq!(
        failed_update(running(true), &both[..1]).await,
        None,
        "older than the running build"
    );
    // The running build is newer than both.
    let newest = Some(Build {
        id: id("20261126T000000Z-fffffff"),
        published: true,
    });
    assert_eq!(failed_update(newest, &both).await, None);
    // A development build reports none.
    assert_eq!(failed_update(None, &both).await, None);
}

/// What `on_placed` was given, and when.
struct Handed {
    placed: Placed,
    build: BuildId,
    at: Instant,
}

const RUNNING_BYTES: &[u8] = b"the running exe";

/// A config that installs into `dir`: `own` is opened on a plain `vilicus.exe` holding
/// [`RUNNING_BYTES`], the quiet moment is `quiet`, and `on_placed` sends into the returned
/// channel (and returns, as a hand-over that failed does).
fn install_config(dir: &Path, quiet: Duration) -> (UpdateConfig, mpsc::Receiver<Handed>) {
    let exe = dir.join("vilicus.exe");
    fs::write(&exe, RUNNING_BYTES).unwrap();
    let mut cfg = UpdateConfig::new(
        exe.clone(),
        running(true),
        Arch::current(),
        dir.join("failed.toml"),
    );
    cfg.own = Some(fs::File::open(&exe).unwrap());
    cfg.quiet = quiet;
    cfg.keys = signing::keys(1);
    let (tx, rx) = mpsc::channel();
    let tx = Mutex::new(tx);
    cfg.on_placed = Some(Arc::new(
        move |_hub: &Hub, placed: Placed, build: BuildId| {
            let at = Instant::now();
            // The test may be over.
            let _ = tx.lock().unwrap().send(Handed { placed, build, at });
        },
    ));
    (cfg, rx)
}

async fn handed_over(rx: mpsc::Receiver<Handed>, within: Duration) -> Option<Handed> {
    tokio::task::spawn_blocking(move || rx.recv_timeout(within).ok())
        .await
        .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn install_waits_for_a_quiet_moment() {
    let dir = tempfile::tempdir().unwrap();
    let quiet = Duration::from_millis(400);
    let (cfg, handed) = install_config(dir.path(), quiet);
    let (addr, hub) = start_hub(cfg).await;
    // Someone types into a session every 100 ms, from before the file arrives.
    let mut typist = connect(addr).await;
    let session = common::spawn(&mut typist, "").await;
    let typing = Arc::new(AtomicBool::new(true));
    let typer = tokio::spawn({
        let typing = typing.clone();
        async move {
            let mut last = Instant::now();
            while typing.load(Ordering::Relaxed) {
                let input = ClientMsg::Input {
                    id: session.id,
                    data: b"x".to_vec(),
                };
                send(&mut typist, input).await;
                last = Instant::now();
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            (typist, last)
        }
    });
    let bytes = good(NEWER);
    let installing = tokio::task::spawn_blocking({
        let hub = hub.clone();
        let bytes = bytes.clone();
        move || install(&hub, &bytes)
    });
    // Typing goes on for 1 s, then stops.
    tokio::time::sleep(Duration::from_secs(1)).await;
    typing.store(false, Ordering::Relaxed);
    let (_typist, last_input) = typer.await.unwrap();
    installing.await.unwrap();
    let h = handed_over(handed, TIMEOUT).await.expect("on_placed");
    assert!(
        h.at >= last_input + quiet,
        "placed {:?} after the last input, before the quiet moment",
        h.at.saturating_duration_since(last_input)
    );
    let after = h.at - last_input;
    assert!(
        after < Duration::from_millis(1500),
        "placed only {after:?} after the last input"
    );
    assert_eq!(h.build, id(NEWER));
    assert_eq!(fs::read(&h.placed.exe).unwrap(), bytes);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_installed_file_is_in_place_and_handed_over() {
    let dir = tempfile::tempdir().unwrap();
    let (cfg, handed) = install_config(dir.path(), Duration::from_millis(50));
    let exe = cfg.exe.clone();
    let (_, hub) = start_hub(cfg).await;
    let bytes = good(NEWER);
    install(&hub, &bytes);
    let h = handed_over(handed, TIMEOUT).await.expect("on_placed");
    assert_eq!(h.build, id(NEWER));
    assert_eq!(h.placed.exe, exe);
    assert_eq!(fs::read(&h.placed.exe).unwrap(), bytes);
    assert_eq!(fs::read(&h.placed.last_good).unwrap(), RUNNING_BYTES);
    let kept = fs::read_to_string(dir.path().join(vilicus_release::FILE_NAME)).unwrap();
    assert_eq!(kept, manifest(NEWER, bytes.len() as u64, &sha(&bytes)));
    assert!(temp_files(dir.path()).is_empty(), "temp file left");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn without_a_handle_on_the_exe_nothing_is_installed() {
    let dir = tempfile::tempdir().unwrap();
    let (mut cfg, handed) = install_config(dir.path(), Duration::from_millis(50));
    cfg.own = None;
    let (_, hub) = start_hub(cfg).await;
    check_release(&hub, |_, _| panic!("network request")).unwrap();
    assert!(
        handed_over(handed, Duration::from_millis(200))
            .await
            .is_none()
    );
    assert_eq!(
        fs::read(dir.path().join("vilicus.exe")).unwrap(),
        RUNNING_BYTES
    );
    assert!(temp_files(dir.path()).is_empty());
    assert!(!dir.path().join(vilicus_release::FILE_NAME).exists());
}

/// A rollback after a signed install puts the last good exe back; the manifest that came with
/// the failed build stays next to it but no longer names the file at the exe's path.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_rollback_leaves_a_manifest_that_no_longer_matches_the_exe() {
    let dir = tempfile::tempdir().unwrap();
    let (cfg, handed) = install_config(dir.path(), Duration::from_millis(50));
    let exe = cfg.exe.clone();
    let (_, hub) = start_hub(cfg).await;
    let bytes = good(NEWER);
    install(&hub, &bytes);
    let h = handed_over(handed, TIMEOUT).await.expect("on_placed");
    let manifest_path = dir.path().join(vilicus_release::FILE_NAME);
    let text = fs::read_to_string(&manifest_path).unwrap();
    let verified = vilicus_release::verify(&text, &signing::keys(1)).unwrap();
    let covers_exe = |manifest: &vilicus_release::Manifest| {
        let on_disk = fs::read(&exe).unwrap();
        manifest.covers(
            NEWER,
            WINDOWS,
            Arch::current(),
            on_disk.len() as u64,
            &sha(&on_disk),
        )
    };
    assert!(
        covers_exe(&verified.manifest).is_ok(),
        "names the installed file"
    );

    vilicus_helper::update::put_back(&h.placed).unwrap();
    assert_eq!(fs::read(&exe).unwrap(), RUNNING_BYTES);
    assert!(covers_exe(&verified.manifest).is_err());
}

/// What the worker asked for: `None` for the manifest, else the build of the archive.
type Fetched = Arc<Mutex<Vec<&'static str>>>;

/// A fake GitHub whose latest release is `build` with `bytes` as its exe; without bytes, the
/// archive isn't there (yet).
fn github(
    build: &'static str,
    bytes: Option<Vec<u8>>,
    fetched: &Fetched,
) -> impl FnMut(&str, u64) -> anyhow::Result<Vec<u8>> + use<> {
    let fetched = fetched.clone();
    let good = good(build);
    move |name, _| {
        if name == vilicus_release::FILE_NAME {
            fetched.lock().unwrap().push("manifest");
            return Ok(manifest(build, good.len() as u64, &sha(&good)).into_bytes());
        }
        fetched.lock().unwrap().push("archive");
        let bytes = bytes.as_ref().ok_or_else(|| anyhow::anyhow!("404"))?;
        Ok(zip("vilicus.exe", bytes))
    }
}

fn count(fetched: &Fetched, what: &str) -> usize {
    fetched
        .lock()
        .unwrap()
        .iter()
        .filter(|f| **f == what)
        .count()
}

/// Answers the worker's waits from `script`, then stops it; keeps how long each was to be.
fn script(script: Vec<Wake>, waits: &Arc<Mutex<Vec<Duration>>>) -> impl FnMut(Duration) -> Wake {
    let waits = waits.clone();
    let mut script = script.into_iter();
    move |timeout| {
        waits.lock().unwrap().push(timeout);
        script.next().unwrap_or(Wake::Stop)
    }
}

/// The scratch `helper.toml` with the "Update automatically" switch.
fn switch(dir: &Path, on: bool) -> PathBuf {
    let file = dir.join("helper.toml");
    set_auto_update(&file, on).unwrap();
    file
}

#[tokio::test]
async fn the_worker_checks_at_once_and_then_every_minute() {
    let (_, hub, setup) = start(running(true)).await;
    let (fetched, waits) = (Fetched::default(), Arc::default());
    Checker::new(
        &hub,
        script(vec![Wake::Timeout; 3], &waits),
        github(RUNNING, None, &fetched),
    )
    .run();
    // Only the manifest: the release is the running build.
    assert_eq!(*fetched.lock().unwrap(), ["manifest"; 4]);
    assert_eq!(*waits.lock().unwrap(), [Duration::from_secs(60); 4]);
    assert!(setup.checked.try_recv().is_err());
}

#[tokio::test]
async fn switched_off_nothing_is_fetched_until_someone_asks() {
    let dir = tempfile::tempdir().unwrap();
    for broken in [false, true] {
        let (mut cfg, checked) = config(
            dir.path().join("vilicus.exe"),
            running(true),
            dir.path().join("failed.toml"),
        );
        let settings = switch(dir.path(), false);
        if broken {
            // It may say off.
            fs::write(&settings, "auto_update = fal").unwrap();
        }
        cfg.settings = Some(settings);
        let (_, hub) = start_hub(cfg).await;
        let (fetched, waits) = (Fetched::default(), Arc::default());
        Checker::new(
            &hub,
            script(vec![Wake::Timeout; 3], &waits),
            github(NEWER, Some(good(NEWER)), &fetched),
        )
        .run();
        assert!(fetched.lock().unwrap().is_empty(), "broken: {broken}");
        Checker::new(
            &hub,
            script(vec![Wake::Asked], &waits),
            github(NEWER, Some(good(NEWER)), &fetched),
        )
        .run();
        assert_eq!(*fetched.lock().unwrap(), ["manifest", "archive"]);
        assert_eq!(checked.try_recv().unwrap().build, id(NEWER));
    }
}

#[tokio::test]
async fn turning_the_switch_on_counts_from_the_next_check() {
    let dir = tempfile::tempdir().unwrap();
    let (mut cfg, checked) = config(
        dir.path().join("vilicus.exe"),
        running(true),
        dir.path().join("failed.toml"),
    );
    let settings = switch(dir.path(), false);
    cfg.settings = Some(settings.clone());
    let (_, hub) = start_hub(cfg).await;
    let fetched = Fetched::default();
    let mut waits = 0;
    let wait = |_| {
        waits += 1;
        if waits == 2 {
            set_auto_update(&settings, true).unwrap();
        }
        if waits < 3 { Wake::Timeout } else { Wake::Stop }
    };
    Checker::new(&hub, wait, github(NEWER, Some(good(NEWER)), &fetched)).run();
    assert_eq!(*fetched.lock().unwrap(), ["manifest", "archive"]);
    assert_eq!(checked.try_recv().unwrap().build, id(NEWER));
}

#[tokio::test]
async fn a_failing_build_is_downloaded_less_and_less_often() {
    let (_, hub, setup) = start(running(true)).await;
    let fetched = Fetched::default();
    let mut checker = Checker::new(&hub, |_| Wake::Stop, github(NEWER, None, &fetched));
    let mut tried = Vec::new();
    for check in 1..=200 {
        let before = count(&fetched, "archive");
        let failed = checker.check(Trigger::Automatic).is_err();
        let downloads = count(&fetched, "archive") - before;
        assert_eq!(failed, downloads == 1, "check {check}");
        if failed {
            tried.push(check);
        }
    }
    assert_eq!(tried, [1, 3, 7, 15, 31, 63, 124, 185]);
    // Every check still looks for another release, and asking tries at once.
    assert_eq!(count(&fetched, "manifest"), 200);
    checker.check(Trigger::Asked).unwrap_err();
    assert_eq!(count(&fetched, "archive"), tried.len() + 1);
    assert!(setup.temp_files().is_empty());
}

#[tokio::test]
async fn another_build_is_tried_at_once_after_a_failing_one() {
    const NEWEST: &str = "20261125T140000Z-ddddddd";
    let (_, hub, setup) = start(running(true)).await;
    let fetched = Fetched::default();
    let mut broken = github(NEWER, None, &fetched);
    let mut fixed = github(NEWEST, Some(good(NEWEST)), &fetched);
    let mut manifests = 0;
    let mut checker = Checker::new(
        &hub,
        |_| Wake::Stop,
        |name: &str, limit| {
            manifests += u32::from(name == vilicus_release::FILE_NAME);
            if manifests < 3 {
                broken(name, limit)
            } else {
                fixed(name, limit)
            }
        },
    );
    checker.check(Trigger::Automatic).unwrap_err();
    checker.check(Trigger::Automatic).unwrap();
    checker.check(Trigger::Automatic).unwrap();
    assert_eq!(setup.checked.try_recv().unwrap().build, id(NEWEST));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn turning_the_switch_off_discards_an_update_that_waits() {
    let dir = tempfile::tempdir().unwrap();
    // Never quiet in this test.
    let (mut cfg, handed) = install_config(dir.path(), Duration::from_secs(3600));
    let settings = switch(dir.path(), true);
    cfg.settings = Some(settings.clone());
    let (_, hub) = start_hub(cfg).await;
    let fetched = Fetched::default();
    let mut polls = 0;
    let wait = |timeout| {
        if timeout == CHECK_EVERY {
            // The waiting update is gone, and the next check would be the timer's.
            return if polls < 100 {
                polls = 100;
                Wake::Timeout
            } else {
                Wake::Stop
            };
        }
        assert_eq!(timeout, Duration::from_secs(1));
        assert_eq!(temp_files(dir.path()).len(), 1, "it waits, downloaded");
        polls += 1;
        if polls == 50 {
            set_auto_update(&settings, false).unwrap();
        }
        Wake::Timeout
    };
    Checker::new(&hub, wait, github(NEWER, Some(good(NEWER)), &fetched)).run();
    assert_eq!(
        *fetched.lock().unwrap(),
        ["manifest", "archive"],
        "downloaded once, and not again with the switch off"
    );
    assert!(temp_files(dir.path()).is_empty());
    assert_eq!(
        fs::read(dir.path().join("vilicus.exe")).unwrap(),
        RUNNING_BYTES
    );
    assert!(handed.try_recv().is_err());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_update_someone_asked_for_is_installed_with_the_switch_off() {
    // Asked for from the start, and asked for while an automatic one waits.
    for asked_first in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let (mut cfg, handed) = install_config(dir.path(), Duration::from_secs(1));
        let settings = switch(dir.path(), !asked_first);
        cfg.settings = Some(settings.clone());
        let (addr, hub) = start_hub(cfg).await;
        // Input just now, so that the update has to wait.
        let mut typist = connect(addr).await;
        let session = common::spawn(&mut typist, "").await;
        let input = ClientMsg::Input {
            id: session.id,
            data: b"x".to_vec(),
        };
        send(&mut typist, input).await;
        let until = Instant::now() + TIMEOUT;
        while hub.idle_for() > Duration::from_millis(150) {
            assert!(Instant::now() < until, "the input never arrived");
            tokio::time::sleep(Duration::from_millis(5)).await;
            let again = ClientMsg::Input {
                id: session.id,
                data: b"x".to_vec(),
            };
            send(&mut typist, again).await;
        }
        let fetched = Fetched::default();
        let mut asked = false;
        let wait = |timeout: Duration| {
            assert_ne!(timeout, CHECK_EVERY, "only one check");
            if !asked {
                asked = true;
                set_auto_update(&settings, false).unwrap();
                return Wake::Asked;
            }
            std::thread::sleep(timeout);
            Wake::Timeout
        };
        let trigger = if asked_first {
            Trigger::Asked
        } else {
            Trigger::Automatic
        };
        let bytes = good(NEWER);
        let taken = Checker::new(&hub, wait, github(NEWER, Some(bytes.clone()), &fetched))
            .check(trigger)
            .unwrap_err();
        assert!(asked, "it had to wait for the input");
        assert!(taken.to_string().contains(NOT_TAKEN_OVER), "{taken:#}");
        assert_eq!(handed.try_recv().unwrap().build, id(NEWER));
        assert_eq!(fs::read(dir.path().join("vilicus.exe")).unwrap(), bytes);
        assert_eq!(*fetched.lock().unwrap(), ["manifest", "archive"]);
    }
}
