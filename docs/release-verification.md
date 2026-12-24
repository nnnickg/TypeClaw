# Release Verification

Use optimized builds from the same commit for both hosts. For every change to
correction behavior, add a shared regression where possible and run matching
cases on [macOS](host-test-matrix.md) and [Windows](windows-acceptance.md).
Use the same pack, equivalent physical keys and the native shortcut. Check
fast typing, exact source restoration, edits after deletion, caret position,
Undo and focus changes. Record physical results separately from automated
probes. Keep any unverified field explicit and resolve behavior gaps before
claiming support on both platforms.

## Version Contract

The root `[workspace.package].version` in `Cargo.toml` is the Rust source of
truth. Workspace crates inherit it, and the CLI prints it through Cargo's
`CARGO_PKG_VERSION`.

The macOS build injects that same Cargo version into
`CFBundleShortVersionString` when it creates `TypeClaw.app`. Release tags must
be `v<version>`.

Update the workspace version and the local crate versions in
`fuzz/Cargo.toml`. Refresh both lockfiles, verify the intended tag and check
the CLI version before committing the manifests and lockfiles together.

```sh
version=$(./scripts/typeclaw-version.sh)
cargo check --workspace
cargo check --manifest-path fuzz/Cargo.toml --bins
./scripts/verify-release-version.sh "v$version"
cargo build --release --locked -p typeclaw-cli
target/release/typeclaw -V
```

Run the [contributor checks](../CONTRIBUTING.md) and the release checks below.
Tag the verified commit. Publishing the GitHub release triggers packaging.

```sh
git tag -a "v$version" -m "v$version"
git push origin main "v$version"
gh release create "v$version" --verify-tag --title "v$version" --generate-notes
```

## Build

```sh
cargo build --release -p typeclaw-cli -p typeclaw-ffi
```

Expected artifacts on macOS:

```text
target/release/typeclaw
target/release/libtypeclaw_ffi.a
target/release/libtypeclaw_ffi.dylib
target/release/libtypeclaw_ffi.rlib
```

The CLI and dylib should be arm64 Mach-O files on Apple Silicon:

```sh
file target/release/typeclaw target/release/libtypeclaw_ffi.dylib
```

## Runtime Smoke

Use an empty config so local user config cannot shadow the embedded defaults:

```sh
touch /tmp/typeclaw-empty.toml
target/release/typeclaw --config /tmp/typeclaw-empty.toml model
target/release/typeclaw --config /tmp/typeclaw-empty.toml predict ghsdbn
target/release/typeclaw --config /tmp/typeclaw-empty.toml pack inspect uk
target/release/typeclaw --config /tmp/typeclaw-empty.toml eval --generated 500
```

Expected:

- `model` reports embedded English and Ukrainian.
- `predict ghsdbn` returns `Ukrainian	привіт`.
- `pack inspect uk` reports `path: embedded`.
- generated eval passes with no failures. Ambiguous exact-English secondary
  cases may be skipped and reported.

## macOS Staticlib Smoke

This verifies Swift can import the local C module map, link the Rust static
archive, and call the FFI:

```sh
make -C macos smoke
```

Expected:

```text
staticlib smoke: observed ghsdbn; host text pass-through ghsdbn
```

## macOS SwiftPM Build

This verifies the Swift library/executable target graph outside the Makefile's
single-module `swiftc` compile path. It builds `TypeClawKit`, runs the SwiftPM
staticlib smoke executable, and builds the agent executable:

```sh
make -C macos swift-package
```

Expected:

- `typeclaw-staticlib-smoke` prints
  `staticlib smoke: observed ghsdbn; host text pass-through ghsdbn`.
- `TypeClaw` builds as a SwiftPM executable linked against `libtypeclaw_ffi.a`.

## macOS Agent Bundle Build

This verifies the background agent app bundle compiles, has a valid plist, has
a generated icon resource, and is ad-hoc signed:

```sh
make -C macos bundle
```

Expected:

- `build/TypeClaw.app/Contents/Info.plist` passes `plutil -lint`.
- `build/TypeClaw.app/Contents/Resources/TypeClaw.icns` exists for Finder/Dock.
- `build/TypeClaw.app/Contents/MacOS/TypeClaw` is a Mach-O executable for the
  local build host architecture.
- `codesign --verify --strict` passes.

## macOS Universal Release Package

The release packaging path builds separate Rust and Swift artifacts for arm64
and x86_64, merges them with `lipo`, ad-hoc signs the app bundle, and writes a
zip. This is intentional: TypeClaw is distributed on a user-trust model.

```sh
rustup target add aarch64-apple-darwin x86_64-apple-darwin
make -C macos release-universal
```

Expected:

- `macos/build/release/TypeClaw.app/Contents/MacOS/TypeClaw` verifies both
  `arm64` and `x86_64` with `lipo -verify_arch`.
- `macos/build/release/TypeClaw.app/Contents/Resources/Legal/` contains
  `LICENSE-MIT`, `NOTICE.md`, `DATA-LICENSE.md`, and `README.md`.
- `codesign --verify --strict` passes for the ad-hoc signature.
- `CFBundleVersion` is set to `<major version>.<git commit count>` and must not
  be `1`.
- `macos/build/release/dist/TypeClaw-macos-universal.zip` exists.

For local single-architecture smoke testing on the current machine only:

```sh
TYPECLAW_MACOS_ARCHS=arm64 make -C macos release-universal
```

The GitHub release workflow builds with `CODESIGN_IDENTITY="-"`. The packaging
scripts reject any other identity, so hardened-runtime entitlements are
intentionally absent. Users who download the zip must explicitly trust the app
on first launch.

For downloaded builds, follow the [checksum and quarantine instructions](../README.md#macos).

To install and start for the current user:

```sh
make -C macos install-user
```

`install-user` stops any running TypeClaw process, copies the app to
`~/Applications/TypeClaw.app`, and opens it. On launch, installed app bundles
register the main app as a login item via `SMAppService`.
First launch requests both Accessibility and Input Monitoring. If Input
Monitoring is denied, the event tap is not created and the app exits with an
explicit permission error.

## macOS Agent Runtime Smoke

Run the [macOS field matrix](host-test-matrix.md) with the embedded pack.
Repeat the automatic and manual cases with an installed external pack after
restarting the agent. Record physical results separately from smoke tests.

## Release Tests

```sh
cargo test --release --workspace
```

This must include the FFI ABI smoke tests:

```text
Running tests/abi_smoke.rs
```

## Coverage

CI enforces `typeclaw-core` line coverage at 40%. To reproduce it locally:

```sh
rustup component add llvm-tools-preview
cargo install cargo-llvm-cov --version 0.8.6 --locked
cargo llvm-cov -p typeclaw-core --locked --summary-only --fail-under-lines 40
```

## macOS Transaction Tests

Build the release Rust static library before running SwiftPM tests:

```sh
cargo build --release --locked -p typeclaw-ffi
CARGO_TARGET_DIR="$PWD/target" RUST_PROFILE=release \
  xcrun swift test --package-path macos -c release
```

## Fuzz Target Build

The fuzz harnesses are kept outside the main workspace and compile with their
own lockfile:

```sh
cargo build --manifest-path fuzz/Cargo.toml --bins --locked
```

For local fuzz campaigns, install `cargo-fuzz` and run a bounded target:

```sh
cargo install cargo-fuzz --locked
cargo fuzz run artifact_decoders -- -max_total_time=60
cargo fuzz run ffi_events -- -max_total_time=60
```

## FFI Symbols

```sh
nm -gU target/release/libtypeclaw_ffi.dylib
```

Compare the exported functions with the [generated C header](../crates/typeclaw-ffi/include/typeclaw.h).
Verify the header against the Rust declarations from the repository root.

```sh
cbindgen --quiet --config cbindgen.toml --crate typeclaw-ffi --output crates/typeclaw-ffi/include/typeclaw.h --verify
```

## Standalone Dylib Caveat

The macOS app bundle links the Rust static archive, so the app packaging script
does not ship `libtypeclaw_ffi.dylib`. Standalone dylib releases still need the
install name rewritten because Cargo points it into the local `target`
directory:

```sh
otool -D target/release/libtypeclaw_ffi.dylib
```

Before shipping a standalone dylib package, rewrite the install name to a
package-relative value, for example:

```sh
install_name_tool -id @rpath/libtypeclaw_ffi.dylib target/release/libtypeclaw_ffi.dylib
```

Do this in the standalone dylib packaging script, not by committing mutated
binary output.
