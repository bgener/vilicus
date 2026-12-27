# Signed updates

Windows and macOS background processes check GitHub Releases independently. The publisher signs the
executable's identity and contents in `vilicus-release.json`. A published mark alone cannot
authorize an update.

See [macOS](#macos) for its separate signed asset and handover.

## Windows checks

1. Download [the latest stable release manifest](https://github.com/drussilla/vilicus/releases/latest/download/vilicus-release.json)
   over HTTPS. Verify the signature against the publisher keys compiled into the running
   build (`crates/release/publisher-keys.txt`). With no keys or no running build ID, skip checks.
2. Require a newer build ID that has never failed here and a Windows entry for this processor
   named `vilicus.exe`. The ID comes from the signed manifest, independent of the Git tag.
3. Download `vilicus-<build>-windows-<arch>.zip` from the same latest release endpoint.
   Both the ZIP and the executable have a 200 MiB limit. Only the root `vilicus.exe` is read.
   It goes into a temporary file next to the running executable.
4. Check the file's actual size, SHA-256 and embedded build ID against the signed manifest.
   Check its published mark and processor type, then recheck eligibility. If the latest
   release changes between requests, a missing or mismatched file fails the check.
5. [Install at a quiet moment](installation.md#updates). Keep the manifest next to the new
   executable. A rollback may leave a stale manifest beside the restored executable.
   The next check always fetches a fresh copy from GitHub.

## macOS

The Mac helper requests `vilicus-release-macos.json` from the same latest stable
release. The original manifest must never contain a Mac entry because existing
clients reject an unknown OS anywhere in the payload. The signing tool rejects
mixed manifests. The Mac manifest uses the same keys, envelope, build IDs and
verification rules, with two entries named `vilicus` for `macos/arm64` and `macos/x64`.
It covers the final code-signed bytes. With a trusted checkout, verify an extracted
Apple silicon download from the repository root (substitute `x64` for Intel).

```sh
cargo run --locked -p vilicus-release -- verify "$HOME/Applications/Vilicus/vilicus-release-macos.json" \
  --file "macos/arm64=$HOME/Applications/Vilicus/vilicus"
```

Only published builds check automatically. The updater looks for
`vilicus-<build>-macos-<arch>.zip`, reads only the root executable, and checks its
Mach-O CPU type, size, hash, stamp and published mark. After 30 seconds without
session input it rechecks the candidate and the installed file's identity, verifies
the macOS signature and runs `build-info`. An atomic rename retains the previous
binary as a hard link until the replacement helper starts. The helper uses `exec`
so its options and launchd job survive. If `exec` fails, it restores the old file
and retries with the old helper. There is no post-launch crash trial on macOS.
The window checks the installed file against the publisher signature before
restarting. A missing or invalid manifest cannot authorize an update.

### Preparing Mac downloads

The release workflow cross-builds Intel on an Apple silicon runner and runs the
native binary. Without Apple credentials, both executables have ad-hoc code
signatures. These are **not notarized**. To enable [Developer ID signing and
notarization](https://developer.apple.com/documentation/security/notarizing-macos-software-before-distribution),
configure all of the following settings together on the trusted repository.

| GitHub Actions setting | Value |
| --- | --- |
| Variable `MACOS_DEVELOPER_ID` | Full `Developer ID Application: … (TEAMID)` identity |
| Secrets `MACOS_CERT_P12`, `MACOS_CERT_PASSWORD` | Base64 PKCS#12 certificate and private key, and its password |
| Secret `MACOS_NOTARY_KEY` | Base64 App Store Connect team API private key (.p8) |
| Variables `MACOS_NOTARY_KEY_ID`, `MACOS_NOTARY_ISSUER` | API key ID and issuer UUID |

The Apple step uses a temporary keychain, hardened runtime, timestamp and
`notarytool`. It must receive an Accepted response for each archive. The
standalone executable has no stapled ticket. Keep access to the signing jobs
restricted to trusted release code and protect build tags. Never add keys to git.

For offline Vilicus publisher signing, run **Checked release archives** on the
reviewed commit. Supply `build_id` as `YYYYMMDDTHHMMSSZ-<commit>` and select
`macos_only` if you already have the other packages. Download the `macos`
artifact into a new directory. Use PowerShell 7 from that same trusted checkout.

```powershell
cargo build --locked -p vilicus-release
./scripts/sign-macos.ps1 -Build $id -Packages ./packages -Tool ./target/debug/vilicus-release.exe -SigningKeyFile $HOME/vilicus-signing.key
```

Set `$id` to the workflow's build ID. The script verifies both binaries, signs a
single Mac manifest, checks it with the compiled publisher keys and puts it into
both ZIPs. Attach both ZIPs and the standalone Mac manifest to the stable release
alongside the original assets. Generate checksums after signing.

## Moving from machine-to-machine updates

Install a build with GitHub checks once on each Windows machine. Older background parts keep
their previous behavior until replaced. New windows never offer builds and new helpers
reject legacy update messages. The wire definitions remain available for compatibility.

## Format

`vilicus-release.json` is an envelope:

```json
{
  "format": "vilicus-release-1",
  "payload": "<base64 of the manifest's JSON bytes>",
  "signatures": [
    { "key": "<key id>", "sig": "<base64 of a 64-byte Ed25519 signature>" }
  ]
}
```

The manifest inside `payload`:

```json
{
  "format": 1,
  "build": "20261209T120000Z-abcdef1",
  "files": [
    { "os": "windows", "arch": "arm64", "name": "vilicus.exe", "size": 123, "sha256": "<64 lowercase hex>" },
    { "os": "windows", "arch": "x64",   "name": "vilicus.exe", "size": 456, "sha256": "…" },
    { "os": "linux",   "arch": "x64",   "name": "vilicus",     "size": 789, "sha256": "…" }
  ]
}
```

- Each signature is Ed25519 over the bytes `vilicus release manifest v1\n` followed by the
  decoded payload, exactly as stored. Readers never re-serialise the manifest before checking it.
- A key id is the first 16 lowercase hex digits of the SHA-256 of the raw 32-byte public key. A
  public key is written `ed25519:<base64 of 32 bytes>`.
- A reader accepts the envelope if at least one signature names a trusted key and is valid. It
  ignores signatures by keys it doesn't know, which allows rotating keys. A signature by a
  trusted key that doesn't verify rejects the whole envelope.
- Envelopes larger than 64 KiB are rejected.
- `os` is `windows` or `linux` in the original manifest and `macos` in its own manifest. `arch` is `arm64` or `x64`.

**This format is a cross-version contract, like protocol version 1.** Other builds read what
this one writes:

- the envelope and manifest fields and their meaning;
- the domain string;
- the key id rule;
- the `ed25519:` key text;
- the file name `vilicus-release.json`.

Add fields only in a way older readers ignore. A different signing scheme needs a new
`format`, and builds that don't know it refuse it.

## Publishing

### One-time key setup (the maintainer)

1. Make a key on a trusted machine:

   ```powershell
   cargo run -p vilicus-release -- keygen --secret-out $HOME\vilicus-signing.key
   ```

   This prints the public key and writes the secret key to the file. It never overwrites an
   existing file.
2. Add the printed public key as a line to `crates/release/publisher-keys.txt` and merge it.
   Only builds made from then on trust it.
3. Store the secret:
   - for local publishing, keep the file outside the repository (back it up offline);
   - for the release workflow, add its content as the repository secret `VILICUS_SIGNING_KEY`
     (`gh secret set VILICUS_SIGNING_KEY < $HOME\vilicus-signing.key`).

### Every release

- **Local:** `.\scripts\build-release.ps1 -Publish -SigningKeyFile $HOME\vilicus-signing.key`
  (or set `VILICUS_SIGNING_KEY`).
  1. The script refuses to start without a key.
  2. It builds and signs one manifest for every exe it built.
  3. It checks the manifest against the keys in `publisher-keys.txt`, and fails if the key isn't
     one of them.
  4. It copies the manifest into each `dist\<arch>\`.

  Only the signing tool gets `VILICUS_SIGNING_KEY`: the script takes it out of the environment
  while it builds, because a build runs code of every dependency. The `sign` job builds the tool
  in a step of its own for the same reason.
- **GitHub (tag `build-…`):** the `sign` job of `release-build.yml` runs after all five
  packages are built.
  1. It signs the Windows/Linux manifest and the separate macOS manifest.
  2. It checks the manifest the same way.
  3. It adds the manifest to each archive and uploads it beside them (artifact
     `signed-release`).
  4. Without the secret, the job fails.

Check any manifest by hand:

```powershell
cargo run -p vilicus-release -- verify dist\x64\vilicus-release.json --file windows/x64=dist\x64\vilicus.exe
```

Publish the standalone manifest and both Windows ZIPs as assets of the stable GitHub
Release. A workflow artifact or a local build alone will not reach running helpers.

### Rotating or revoking a key

- **Rotating:** add the new public key next to the old one and publish a build signed with the
  old key, so machines learn the new key. Then sign with the new key, and later remove the old
  key.
- **Revoking (a leaked key):** remove the key from `publisher-keys.txt` at once and publish a
  build signed with a remaining key. Machines still running a build that trusts the leaked key
  accept builds signed with it until they update.

## Code and tests

- **The format, signing and verification:** `crates/release`, with unit tests and the
  `vilicus-release` tool. `tests/cli.rs` covers publishing with test keys.
- **Release checks and installation** live in `crates/helper/src/update.rs`.
  `crates/helper/tests/receiving.rs` exercises in-memory releases, refusal of peer offers,
  quiet installation, watcher hand-over and rollback in temporary folders.
- **Across versions:** `crates/protocol` tests that `update_begin` with and without a manifest
  is read across versions.
- **Test keys:** tests use only fixed test keys (`vilicus_release::testing`), never the
  publisher's.
