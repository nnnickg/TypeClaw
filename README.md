<p align="center">
  <img src="macos/Resources/TypeClaw.png" width="96" alt="">
</p>

<h1 align="center">TypeClaw</h1>

<p align="center">
  <strong>Wrong keyboard layout? Again?</strong><br>
  TypeClaw fixes the word you just typed and switches layouts for the next one.<br>
  It runs offline in the background on macOS.
</p>

<p align="center">
  <a href="https://github.com/nnnickg/TypeClaw/releases/latest/download/TypeClaw-macos-universal.zip"><img src=".github/assets/download-macos.svg" width="206" alt="Download for macOS · Apple Silicon and Intel"></a>
</p>

<p align="center">
  <a href="https://github.com/nnnickg/TypeClaw/releases/latest">Release notes and checksums</a>
</p>

## What's in here

| What you want | How it works |
| --- | --- |
| Fix a word as you type | Keep typing. TypeClaw corrects the word when it recognizes the wrong layout. |
| Fix an earlier word | Click inside the word and tap <kbd>Option</kbd>. |
| Switch back | Tap the same key again. |

Tap the key on its own. You can also use the arrow keys to move into a
word or edit it first. TypeClaw converts the whole word and keeps the
caret in place. After a space, the shortcut changes only the layout.
[How TypeClaw picks a layout](docs/layouts.md)

## Getting started

Enable **English** and **your secondary keyboard** in your system settings.
Ukrainian is built in. For another language, [install a compatible pack](#configuration).

### macOS

1. Unzip the download. Move `TypeClaw.app` to `/Applications` or
   `~/Applications` and open it from there.
2. In **System Settings → Privacy & Security**, enable **Input Monitoring**
   and allow TypeClaw to control the editors you use. Depending on your macOS
   version, look under **Accessibility** or **System & App Protection Override → Choose Apps**.
3. Quit and reopen TypeClaw. If it stops working after an update, check both
   permissions for the new copy. [Permission help](docs/operator-runbook.md#permissions)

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

### Try it

Open a blank document in TextEdit. With your secondary layout
active, press the physical keys for `hello` on the English keyboard. You
should see `hello` and be typing in English for the next word.

### Editor support

TypeClaw checks the focused field, word and caret before editing. Support
depends on the text ranges the editor exposes. Undo grouping varies by editor.
See the [macOS field checks](docs/host-test-matrix.md) for coverage and limitations.

## Privacy

Typing stays on your device. The desktop agent works offline and sends no
keystrokes, text, telemetry or crash reports. TypeClaw skips recognized
password fields and terminals. Read about [macOS permissions](docs/privacy.md).

## Configuration

| Platform | Config file | Local packs |
| --- | --- | --- |
| macOS | `~/.config/typeclaw/config.toml` | `~/Library/Application Support/TypeClaw/packs/` |

TypeClaw uses English and one secondary language at a time. To change
the secondary language, put the unpacked [language pack](docs/pack-spec.md) in
`<packs directory>/<pack ID>/`. Set `secondary` to the ID from `pack.toml`,
enable the matching keyboard in your OS and restart TypeClaw.

Create the TOML file if needed. Use bundle IDs for exclusions.

```toml
[language]
# Built-in default. Replace with your installed pack ID.
secondary = "uk"

[apps]
# Skip both automatic and manual switching.
disable_bundle_ids = []  # e.g. ["dev.zed.Zed"]

# Keep manual switching available.
disable_auto_bundle_ids = []  # e.g. ["com.microsoft.VSCode"]
```

The shortcuts are fixed. You can adjust the [scoring settings](docs/engine.md).

## Building from source

The desktop downloads and the CLI are separate. The compiled models are
included, so you can skip the corpus download. Install the CLI from the
repository root.

```sh
cargo install --locked --path crates/typeclaw-cli
typeclaw predict hello
typeclaw --help
```

| Target | Command |
| --- | --- |
| macOS app | `make -C macos bundle` |
| macOS user install | `make -C macos install-user` |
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
The [macOS agent](macos) uses the [C ABI](crates/typeclaw-ffi).

[Contributor checks and benchmarks](CONTRIBUTING.md) ·
[Architecture](docs/architecture.md) · [Engine invariants](docs/invariants.md) ·
[Calibration](docs/calibration.md) · [Artifact format](docs/artifact-format.md) ·
[Host tests](docs/host-test-matrix.md) · [Release verification](docs/release-verification.md)

</details>

## License

[MIT](LICENSE-MIT) covers the source code. The embedded models have separate
[data licensing terms](DATA-LICENSE.md). See the [notice](NOTICE.md) for attribution.
