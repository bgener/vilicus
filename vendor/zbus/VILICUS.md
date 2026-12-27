# Vilicus backport for Linux accessibility

This is the library from [zbus 5.19.0](https://crates.io/crates/zbus/5.19.0)
(upstream commit 7518d73db4dbf830ec1c9c43865bf8aeae9a8ffd).
The published crate has SHA-256
`5db4be7c075cb421e4b7ee645541604239bd243ba7c357511f4ff3a74b555907`.
The normalized manifest drops standalone examples, tests, benchmarks and
development dependencies. The local package is unpublished and carries
the build suffix `+vilicus.1`. See LICENSE for the MIT notice.

AccessKit still uses zbus 5. To address
[RUSTSEC-2026-0724](https://rustsec.org/advisories/RUSTSEC-2026-0724.html),
we adapted [the upstream fix](https://github.com/z-galaxy/zbus/pull/2251)
for the older API. Under `src/message`, `field_code.rs` and `fields.rs`
ignore unknown nonzero field codes after consuming their values, and
`header.rs` masks unknown flags. The Linux tests in
`crates/app/tests/dbus_headers.rs` exercise these changes.

In `src/connection/socket/unix.rs` the credential lookup also checks
the return code, result and username of `getpwuid_r` before forwarding
the name from the caller-owned record to `getgrouplist`. This avoids
dereferencing an output pointer flagged by CodeQL in PR #54.

Monitor zbus advisories manually while this local patch is in use.
Once the accessibility stack uses a fixed upstream release (6.9.0 or
later), remove this copy, the workspace patch and exclusion, the Linux
test dependency and tests, and the extra license step in release packaging.
