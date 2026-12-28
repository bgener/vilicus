//! macOS installs a new inode beside the current command-line executable. A
//! successful exec keeps the launchd job, PID, environment and original options.
//! Session hosts are independent and reconnect after the helper comes back.
use super::*;
use std::os::unix::{
    fs::{MetadataExt, PermissionsExt},
    process::CommandExt,
};
use std::process::Command;

pub(crate) fn configuration(exe: &Path) -> Option<UpdateConfig> {
    let build = vilicus_build::current().filter(|b| b.published)?;
    let exe = exe.canonicalize().ok()?;
    let failed = crate::config::config_dir().join("update-failed.toml");
    let mut cfg = UpdateConfig::new(exe.clone(), Some(build), Arch::current(), failed);
    cfg.own = File::open(&exe).ok();
    cfg.settings = Some(crate::config::config_file());
    cfg.on_placed = Some(Arc::new(relaunch));
    Some(cfg)
}

fn owned(path: &Path, directory: bool) -> io::Result<fs::Metadata> {
    let m = path.symlink_metadata()?;
    let expected = if directory { m.is_dir() } else { m.is_file() };
    if !expected || m.uid() != crate::unix::uid() || m.mode() & 0o022 != 0 {
        return Err(io::Error::other(
            "install Vilicus in a private, user-owned directory",
        ));
    }
    Ok(m)
}

fn same_installation(exe: &Path, own: &File) -> io::Result<()> {
    owned(
        exe.parent()
            .ok_or_else(|| io::Error::other("no install directory"))?,
        true,
    )?;
    let current = owned(exe, false)?;
    let running = own.metadata()?;
    if (current.dev(), current.ino()) != (running.dev(), running.ino()) {
        return Err(io::Error::other(
            "the installed executable changed during the update",
        ));
    }
    Ok(())
}

fn swap(exe: &Path, own: &File, temp: &Path) -> io::Result<Placed> {
    same_installation(exe, own)?;
    // No gap at the installed path. A hard link preserves the exact old code
    // signature for recovery. The next helper's ordinary startup cleans it up.
    let last_good = temp_name(exe);
    fs::hard_link(exe, &last_good)?;
    fs::rename(temp, exe).inspect_err(|_| remove_temp(&last_good))?;
    Ok(Placed {
        exe: exe.into(),
        last_good,
        moved_aside: Vec::new(),
    })
}

fn preflight(path: &Path, id: &BuildId, arch: Arch) -> io::Result<()> {
    let signed = Command::new("/usr/bin/codesign")
        .args(["--verify", "--strict"])
        .arg(path)
        .output()?;
    if !signed.status.success() {
        return Err(io::Error::other("macOS code signature verification failed"));
    }
    // A valid publisher signature and a valid Mach-O header alone don't tell
    // us whether this Mac's dynamic loader can actually start the new binary.
    let result = Command::new(path).arg("build-info").output()?;
    if !result.status.success()
        || String::from_utf8_lossy(&result.stdout).trim()
            != format!("{} published {}", id.as_str(), arch.as_str())
    {
        return Err(io::Error::other("new executable failed its startup check"));
    }
    Ok(())
}

fn failed(cfg: &UpdateConfig, id: &BuildId, reason: &io::Error) {
    if let Err(e) = record_failed(
        &cfg.failed_file,
        &FailedUpdate {
            build: id.as_str().into(),
            reason: reason.to_string(),
        },
    ) {
        log::line(format!("update: could not record failed release: {e}"));
    }
}

pub(super) fn replace(cfg: &UpdateConfig, own: &File, checked: &Checked) -> io::Result<Placed> {
    same_installation(&cfg.exe, own)?;
    let path = &checked.temp;
    owned(path, false)?;
    // Recheck the file after the potentially unbounded wait for idle.
    let signed = vilicus_release::verify(&checked.manifest, &cfg.keys).map_err(io::Error::other)?;
    check(cfg, path, &signed.manifest, "vilicus").map_err(io::Error::other)?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o755))?;
    preflight(path, &checked.build, cfg.arch).inspect_err(|e| failed(cfg, &checked.build, e))?;
    swap(&cfg.exe, own, path)
}

fn relaunch(hub: &Hub, placed: Placed, build: BuildId) {
    let exec = || {
        Command::new(&placed.exe)
            .args(std::env::args_os().skip(1))
            .exec()
    };
    hub.shutdown();
    // exec returns only on failure. Restore and relaunch the previous helper.
    let error = exec();
    if let Some(cfg) = hub.update_config() {
        failed(cfg, &build, &error);
    }
    log::line(format!("update: couldn't start the new helper: {error}"));
    let error = match fs::rename(&placed.last_good, &placed.exe) {
        Ok(()) => exec(),
        Err(e) => e,
    };
    log::line(format!("update: couldn't restore the old helper: {error}"));
    std::process::exit(1)
}

/// Only the window's own installed path can be restarted. Never run a path
/// supplied by a peer. Verify the signed replacement again on the button click.
pub fn restart_verified(exe: &Path, window: &Build) -> bool {
    let verify = || -> anyhow::Result<()> {
        let path = exe.with_file_name(vilicus_release::MACOS_FILE_NAME);
        ensure!(owned(&path, false)?.len() <= vilicus_release::MAX_ENVELOPE as u64);
        ensure!(owned(exe, false)?.len() <= MAX_SIZE);
        let cfg = UpdateConfig::new(
            exe.into(),
            Some(window.clone()),
            Arch::current(),
            crate::config::config_dir().join("update-failed.toml"),
        );
        let signed = vilicus_release::verify(&fs::read_to_string(path)?, &cfg.keys)
            .map_err(anyhow::Error::msg)?;
        check(&cfg, exe, &signed.manifest, "vilicus")
    };
    verify().is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    // Exercise the native installer on a real, ad-hoc signed Mach-O. Everything
    // including the publisher key, helper configuration and release is synthetic.
    #[test]
    fn signed_mac_zip_preflights_installs_and_announces_the_new_build() {
        use sha2::{Digest, Sha256};
        use std::io::Write;
        use vilicus_release::{MACOS, MACOS_FILE_NAME, testing};

        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::set_permissions(root, fs::Permissions::from_mode(0o700)).unwrap();
        let exe = root.join("vilicus");
        fs::write(&exe, b"old").unwrap();
        fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).unwrap();
        let arch = Arch::current();
        let new = "20261209T120000Z-abcdef1";
        let src = root.join("test.c");
        let binary = root.join("candidate");
        fs::write(
            &src,
            format!(
                r#"#include <stdio.h>
const char stamp[] = "VILICUS-STAMP-v1|{new}|1|END";
int main(void) {{ puts("{new} published {}"); return 0; }}
"#,
                arch.as_str()
            ),
        )
        .unwrap();
        assert!(
            Command::new("/usr/bin/cc")
                .arg(&src)
                .arg("-o")
                .arg(&binary)
                .status()
                .unwrap()
                .success()
        );
        assert!(
            Command::new("/usr/bin/codesign")
                .args(["--force", "--sign", "-"])
                .arg(&binary)
                .status()
                .unwrap()
                .success()
        );
        let bytes = fs::read(binary).unwrap();
        let hash = format!("{:x}", Sha256::digest(&bytes));
        let manifest = testing::signed(
            &testing::key(2),
            new,
            &[(MACOS, arch, bytes.len() as u64, &hash)],
        );
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        zip.start_file("vilicus", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(&bytes).unwrap();
        let archive = zip.finish().unwrap().into_inner();

        let old = Build {
            id: BuildId::parse("20261208T120000Z-abcdef1").unwrap(),
            published: true,
        };
        let mut cfg = UpdateConfig::new(exe.clone(), Some(old), arch, root.join("failed.toml"));
        cfg.keys = testing::keys(2);
        cfg.own = Some(File::open(&exe).unwrap());
        cfg.quiet = Duration::ZERO;
        let (send, received) = std::sync::mpsc::channel();
        cfg.on_placed = Some(Arc::new(move |_, placed, id| {
            send.send((placed, id)).unwrap()
        }));
        let hub = Hub::new(crate::HubConfig {
            update: Some(cfg),
            ..Default::default()
        });
        let result = Checker::new(
            &hub,
            |_| Wake::Stop,
            |name: &str, _| {
                if name == MACOS_FILE_NAME {
                    return Ok(manifest.as_bytes().to_vec());
                }
                assert_eq!(name, format!("vilicus-{new}-macos-{}.zip", arch.as_str()));
                Ok(archive.clone())
            },
        )
        .check(Trigger::Automatic);
        hub.shutdown();
        // The hook above returns, as a hand-over that failed does.
        assert!(
            result
                .unwrap_err()
                .to_string()
                .contains("couldn't take over")
        );
        let (placed, id) = received.try_recv().unwrap();
        assert_eq!(id.as_str(), new);
        assert_eq!(fs::read(placed.last_good).unwrap(), b"old");
        assert_eq!(fs::read(exe).unwrap(), bytes);
        assert_eq!(
            fs::read_to_string(root.join(MACOS_FILE_NAME)).unwrap(),
            manifest
        );
    }

    #[test]
    fn replacement_is_atomic_and_refuses_a_second_install_over_another_inode() {
        let dir = tempfile::tempdir().unwrap();
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
        let exe = dir.path().join("vilicus");
        fs::write(&exe, b"old").unwrap();
        fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).unwrap();
        let own = File::open(&exe).unwrap();
        let temp = dir.path().join("candidate");
        fs::write(&temp, b"new").unwrap();
        fs::set_permissions(&temp, fs::Permissions::from_mode(0o755)).unwrap();
        let placed = swap(&exe, &own, &temp).unwrap();
        assert_eq!(fs::read(&exe).unwrap(), b"new");
        assert_eq!(fs::read(&placed.last_good).unwrap(), b"old");
        fs::write(&temp, b"stale").unwrap();
        assert!(swap(&exe, &own, &temp).is_err());
        assert_eq!(fs::read(&exe).unwrap(), b"new");
        fs::rename(placed.last_good, &exe).unwrap();
        assert_eq!(fs::read(&exe).unwrap(), b"old");
    }
}
