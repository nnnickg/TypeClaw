<p align="center">
  <img src="macos/Resources/TypeClaw.png" width="96" alt="">
</p>

<h1 align="center">TypeClaw</h1>

<p align="center">
  <strong>Typed with the wrong keyboard layout?</strong><br>
  TypeClaw is an automatic keyboard layout switcher for macOS and Windows 11.<br>
  It corrects the word and switches layouts as you type, entirely offline.
</p>

<p align="center">
  <a href="https://github.com/nnnickg/TypeClaw/releases/latest/download/TypeClaw-macos-universal.zip"><img src=".github/assets/download-macos.svg" width="206" alt="Download for macOS · Apple Silicon and Intel"></a>
  &nbsp;
  <a href="https://github.com/nnnickg/TypeClaw/releases/latest/download/TypeClaw-Windows11-x64.zip"><img src=".github/assets/download-windows.svg" width="206" alt="Download for Windows 11 · x64"></a>
</p>

<p align="center">
  <code>руддщ</code> → <strong>hello</strong> &nbsp; · &nbsp;
  <a href="https://github.com/nnnickg/TypeClaw/releases/latest">Release notes and checksums</a>
</p>

## Getting started

Install both keyboard layouts in your OS. TypeClaw includes **English and Ukrainian**
and supports one secondary language at a time. You can add another language
with a [local pack](docs/pack-spec.md).

| Platform | Setup | Manual switch |
| --- | --- | --- |
| **macOS** | Unzip, move `TypeClaw.app` to Applications and open it. Allow Accessibility and Input Monitoring. | Tap <kbd>Option</kbd> |
| **Windows 11 x64** | Extract the ZIP and run `typeclaw-windows.exe`. For launch at sign-in, use `install-user.cmd`. | Tap <kbd>Left Alt</kbd> |

TypeClaw runs in the background. Try typing `руддщ` with Ukrainian active.
When TypeClaw recognizes the word, it changes it to `hello` and switches to
English for the next key. To switch manually, tap the key above on its own.
After a space, the tap changes only the layout.

**macOS** uses an ad-hoc signature. The app is not notarized, so macOS may
require approval on first launch. See the [macOS troubleshooting guide](docs/operator-runbook.md).

**Windows** uses native Edit and RichEdit controls where available. The
[Windows test build](docs/windows-acceptance.md) also probes accessible text
ranges in other editors. Physical checks are pending. The executable is unsigned. See [Windows setup and limitations](docs/windows.md).

## Privacy

Typing stays on your device. The desktop agents work offline and send no
keystrokes, text, telemetry or crash reports. TypeClaw skips recognized
password fields and terminals. Read about [macOS permissions](docs/privacy.md)
and [Windows text access](docs/windows.md#limits-and-privacy).

## Configuration

Edit `~/.config/typeclaw/config.toml` on macOS or
`%USERPROFILE%\.config\typeclaw\config.toml` on Windows, then restart TypeClaw.
Use bundle IDs on macOS and lowercase executable names on Windows.

```toml
[language]
secondary = "uk"

[apps]
# Skip both automatic and manual switching.
disable_bundle_ids = ["dev.zed.Zed", "example.exe"]

# Keep manual switching available.
disable_auto_bundle_ids = ["com.microsoft.VSCode", "notepad.exe"]
```

Leave the lists empty to use the default app policy. The manual keys are fixed.
See [scoring settings](docs/engine.md) and [language pack specs](docs/pack-spec.md).

## Building from source

The repository includes the compiled English and Ukrainian models.
A normal build needs no corpus downloads.

```sh
# CLI
cargo install --locked --path crates/typeclaw-cli
typeclaw predict руддщ
typeclaw --help
```

| Target | Command |
| --- | --- |
| macOS app | `make -C macos bundle` |
| macOS user install | `make -C macos install-user` |
| Windows agent on Windows | `cargo build --release --locked -p typeclaw-windows` |
| Workspace tests | `cargo test --workspace --locked` |

<details>
<summary>CLI, language packs and model data</summary>

```sh
# Inspect a decision or follow each key.
typeclaw predict --json руддщ
typeclaw type руддщ
typeclaw model
typeclaw repl
printf 'руддщ\nhello\n' | typeclaw stream

# Create a commented config or inspect effective settings.
typeclaw config init
typeclaw config show

# Build a language pack from a local spec.
cargo run --release -p typeclaw-data -- build-pack ./secondary.toml --out /tmp/secondary.typeclaw-pack
typeclaw pack install /tmp/secondary.typeclaw-pack
typeclaw pack list
typeclaw pack use secondary
typeclaw pack inspect secondary

# Generate completions for your shell.
typeclaw completions zsh
typeclaw completions bash
```

`TYPECLAW_CONFIG` selects a config file. `TYPECLAW_PACK_DIR` overrides the pack
directory. `TYPECLAW_DATA_DIR` overrides the English and Ukrainian model data
and requires `language.secondary = "uk"`.

To regenerate the embedded models, run `cargo run --release -p typeclaw-data`.
This downloads about 3.7 GB to `target/typeclaw-data-cache/` and writes
compiled artifacts to `crates/typeclaw-core/data/`. The runtime uses only the
compiled artifacts.

</details>

<details>
<summary>Development and verification</summary>

The [Rust core](crates/typeclaw-core) handles scoring and layout decisions.
The [Windows agent](crates/typeclaw-windows) calls it directly. The
[macOS agent](macos) uses the [C ABI](crates/typeclaw-ffi).

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo build --manifest-path fuzz/Cargo.toml --bins --locked
cargo bench -p typeclaw-core
cargo bench -p typeclaw-ffi
typeclaw eval
typeclaw eval --generated 500

# macOS
make -C macos smoke
make -C macos swift-package
make -C macos release-universal
cbindgen --quiet --config cbindgen.toml --crate typeclaw-ffi --output crates/typeclaw-ffi/include/typeclaw.h --verify
```

[Architecture](docs/architecture.md) · [Engine invariants](docs/invariants.md) ·
[Calibration](docs/calibration.md) · [Artifact format](docs/artifact-format.md) ·
[Host tests](docs/host-test-matrix.md) · [Release verification](docs/release-verification.md)

</details>

## License

[MIT](LICENSE-MIT) covers the source code. The embedded models have separate
[data licensing terms](DATA-LICENSE.md) and [attribution](NOTICE.md).
