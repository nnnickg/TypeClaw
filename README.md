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
  <a href="https://github.com/nnnickg/TypeClaw/releases/latest">Release notes and checksums</a>
</p>

## Getting started

Enable **English** and **your secondary keyboard** in system settings.
TypeClaw includes Ukrainian by default. To use another language,
[install its pack](#configuration) and select it in your config.

TypeClaw runs in the background. With your secondary layout active, press the
physical keys for `hello` on the English layout. When TypeClaw recognizes the
word, it replaces the text and switches to English.

**To switch manually**, tap <kbd>Option</kbd> on macOS or <kbd>Left Alt</kbd>
on Windows by itself. Click inside a word, move there with the arrow keys,
or edit it first. The shortcut converts the whole word and keeps the caret
in place. Tap again to switch back. After a space, only the layout changes.
[How TypeClaw remembers your keyboard](docs/layouts.md)

### macOS

1. Unzip the download. Move `TypeClaw.app` to `/Applications` or
   `~/Applications` and open it from there.
2. Allow **Accessibility** and **Input Monitoring** when prompted.
   Check both permissions under **System Settings → Privacy & Security**.
3. Quit and reopen TypeClaw after granting access. [Permission help](docs/operator-runbook.md#permissions)

**If macOS blocks the first launch**, try [Open Anyway](https://support.apple.com/en-us/102445)
under **Privacy & Security** after opening the app once. TypeClaw is ad-hoc
signed and has no Apple notarization.

If the download is still quarantined, compare the ZIP's SHA-256 with the
[release checksum](https://github.com/nnnickg/TypeClaw/releases/latest/download/TypeClaw-macos-universal.zip.sha256).

```sh
shasum -a 256 "$HOME/Downloads/TypeClaw-macos-universal.zip"
```

Only if the hash matches and you trust this copy, remove the quarantine
attribute from that app alone. For a system-wide install, use
`app="/Applications/TypeClaw.app"` on the first line.

```sh
app="$HOME/Applications/TypeClaw.app"
xattr -d com.apple.quarantine "$app"
open "$app"
```

### Windows 11

Extract the ZIP. Run **one** of these as your regular user.

- **Start at sign-in** — run `install-user.cmd`. It keeps your existing configuration.
- **Portable** — run `typeclaw-windows.exe` from the extracted folder.

The app is unsigned. Check the [release checksum](https://github.com/nnnickg/TypeClaw/releases/latest/download/TypeClaw-Windows11-x64.zip.sha256)
before running it. Right-click the tray icon to quit.
[Windows setup and removal](docs/windows.md)

### Editor support

TypeClaw checks the focused field, word and caret before editing. Support
depends on the text ranges the editor exposes. Undo grouping varies by editor.
See the [macOS field checks](docs/host-test-matrix.md) and
[Windows field checks](docs/windows-acceptance.md) for coverage and limitations.

## Privacy

Typing stays on your device. The desktop agents work offline and send no
keystrokes, text, telemetry or crash reports. TypeClaw skips recognized
password fields and terminals. Read about [macOS permissions](docs/privacy.md)
and [Windows text access](docs/windows.md#limits-and-privacy).

## Configuration

| Platform | Config file | Local packs |
| --- | --- | --- |
| macOS | `~/.config/typeclaw/config.toml` | `~/Library/Application Support/TypeClaw/packs/` |
| Windows | `%USERPROFILE%\.config\typeclaw\config.toml` | `%USERPROFILE%\.local\share\typeclaw\packs\` |

Use English with any [compatible language pack](docs/pack-spec.md).
To change the secondary language, put the unpacked files under
`<packs directory>/<pack ID>/`, set `secondary` to the ID from `pack.toml`,
enable the matching keyboard in your OS and restart TypeClaw.
One secondary language is active at a time.

Create the config file if needed. Both apps use the same TOML settings for
languages and exclusions. Use bundle IDs on macOS and lowercase executable names on Windows.

```toml
[language]
# Built-in default. Replace with your installed pack ID.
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
typeclaw predict hello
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
typeclaw predict --json hello
typeclaw type hello
typeclaw model
typeclaw repl
printf 'hello\nworld\n' | typeclaw stream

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
