# Architecture

## Shared editor contract

Both hosts feed physical actions into the same [Rust typing session](../crates/typeclaw-core/src/typing.rs).
It tracks the exact source pair, pending correction, edits and caret offset.
Manual requests wait 15 ms. For automatic proposals, Rust compares the
frequency of the proposed word with the combined frequency of longer words
in the existing prefix sample. It waits 80 ms when continuations dominate
and 15 ms when the complete word dominates. A tie uses typing cadence.
Another letter can resume the queued token on its original map.
An unmodified Space can instead finish the proposal after 2 ms. Rust requires
the exact word and a single space or nonbreaking space in the editor.

The adapter supplies a bounded [snapshot](../crates/typeclaw-core/src/edit.rs)
around a collapsed caret. `Typing::prepare` resolves the whole word and the
caret offset. It permits one delayed read if the provider still shows the
immediate previous token. The adapter must verify the same field and a one-unit
caret advance. Never repeat a write.

After verifying the edit and caret, the adapter requests the destination once
and passes the observed source ID to `Typing::check_source`. An unchanged source
can take up to 250 ms to settle. A different source cancels confirmation.
The confirmed destination becomes the active map for subsequent keys.
Space clears the previous word's toggle history and keeps the active map.

When input overlaps a switch, both adapters report the overlap to Rust.
A fresh snapshot must match the converted prefix and every new stroke on
the two bound maps, in order, with at most one transition to the destination.
Across a space the previous edit must still be adjacent and only the new
word is eligible. Already correct text requires no write. A different field,
source pair, caret or spelling invalidates recovery.

macOS owns Accessibility, Unicode delivery and input-source selection.
The [Windows adapter](windows.md#limits-and-privacy) owns UI Automation, native
Edit messages, Word ranges, optional IAccessible2 range edits and HKL changes.
It uses a whole-value setter only for an exact single-word plain field.

## macOS event flow

```text
keyDown
-> Swift host reads cached host context
-> Swift translates the event to TcEvent
-> Rust observes the event and updates token/layout state
-> macOS/app inserts the key normally
-> on a switch decision, Swift replaces the just-typed token once
-> Swift schedules a real input-source switch for future keys
```

TypeClaw is a pass-through state machine. It does not compose inline text, draw
an overlay, or call host insertion/replacement APIs per key. Host mutation is a
single explicit token-replacement side effect when Rust decides the active token
belongs to the other layout.

The embedded default language pair is English plus Ukrainian. External packs
replace only the secondary side.

## Crates

### `typeclaw-core`

Pure Rust. Hot path has no I/O. It owns:

- `PhysicalKey`, `LetterEvent`, `InputEvent`
- token buffer and rendered layout candidates
- scoring and layout decisions
- `Engine::observe(InputEvent) -> ObservationOutput`
- `Engine::force_switch_layout() -> ObservationOutput`

The engine returns state notifications, not text:

- `ObservationAction::None`
- `ObservationAction::SwitchFutureLayout(Layout)`
- `ObservationAction::ResetToken`

`docs/invariants.md` is the contract for host behavior.

### `typeclaw-host-config`

Rust config and host-policy layer shared by CLI and FFI. It owns TOML parsing,
environment overrides, default config paths, app disable policy, and host-surface
classification from bundle id, secure-input state, and Accessibility facts.

The app policy surface is intentionally small:

- `disable_bundle_ids`: full bypass, including manual Option.
- `disable_auto_bundle_ids`: automatic switching disabled, manual Option still
  allowed in normal non-secure fields.

There is no live-rendering policy because there is no live composition path.

### `typeclaw-ffi`

C ABI for the macOS bundle. The hot path is:

- `typeclaw_engine_observe(engine, TcEvent, *out TcObservation)`
- `typeclaw_engine_force_switch_layout(engine, *out TcObservation)`
- `typeclaw_engine_reset_token`
- `typeclaw_engine_reset_layout`
- `typeclaw_engine_set_host_context`
- `typeclaw_engine_current_layout`
- `typeclaw_engine_token_len`
- `typeclaw_engine_queued_automatic`
- `typeclaw_engine_delay_ms`
- `typeclaw_engine_sample_radius`
- `typeclaw_engine_prepare_edit`
- `typeclaw_engine_check_source`
- `typeclaw_engine_pending_replacement_delete_count`
- `typeclaw_engine_pending_replacement_utf8_len`
- `typeclaw_engine_pending_replacement_inverse_utf8_len`
- `typeclaw_engine_copy_pending_replacement_inverse_utf8`
- `typeclaw_engine_take_pending_replacement_utf8`

`TcObservation` is lifetime-free and text-free:

```c
typedef struct {
    uint8_t tag;
    uint8_t layout;
} TcObservation;
```

### `typeclaw-cli`

CLI tools use the same observer engine. `predict`, `stream`, and `eval` inspect
the engine's final candidates/layout; they do not simulate committed host text as
engine output. `repl` shows pass-through host text plus the observed state trace.

### `macos/`

The macOS target is an LSUIElement background agent plus Swift wrappers:

- `TypeClawKit/Engine.swift` wraps `TcEngine*` and decodes `TcObservation`.
- `TypeClawKit/HostConfig.swift` wraps opaque Rust config/policy.
- `TypeClawKit/KeyCodeMap.swift` maps ANSI virtual keycodes to Rust physical
  key indices.
- `TypeClawKit/TextReplacer.swift` owns the cancellable replacement transaction
  and an injectable synthetic-event boundary used by deterministic Swift tests.
- `TypeClawAgent/main.swift` installs a listen-only `CGEventTap`, observes
  keys, replaces switched tokens by selecting the previous tracked token and
  posting Unicode over that selection, and selects real macOS keyboard input
  sources for future keys. Installed app
  bundles register the main app with `SMAppService` so TypeClaw launches at
  login. Startup explicitly requests Accessibility and Input Monitoring before
  creating the event tap.
- `TypeClawSmoke/main.swift` verifies the static archive and pass-through
  observer behavior.
- `TypeClawKitTests/TextReplacerTests.swift` covers cancellation, focus
  invalidation, and synthetic-event failure before transaction completion.

The old compositor files are gone. There is no inline rendering path and no
per-key direct-commit path.

Startup is fail-fast. If config loading, engine construction, event-tap
creation, or run-loop source creation fails, the macOS agent reports the error
and exits non-zero rather than running as a disabled accessory process.

## Data Flow

1. The listen-only event tap receives a raw `CGEvent`.
2. Swift cancels pending standalone Option switch if a real key arrives.
3. Swift uses cached host facts/policy only. AX refresh runs asynchronously off
   the key path and publishes a fresh policy when ready.
4. Secure, terminal, and disabled surfaces reset/bypass the engine.
5. Printable letters are sent as physical-key `TcEvent`s.
6. Rust handles delimiters, resuming a queued proposal, token scoring and
   verified manual toggles. Standalone Option requests a manual switch.
7. Swift schedules the delay returned by Rust and supplies the focused
   editor sample. Rust checks the word before Swift requests a selection.
8. Swift verifies the selection, posts Unicode once, checks the inserted
   text and restores the caret. A focus change or unexpected range stops
   the operation.
9. Swift requests the destination and reports the actual source to Rust.
   The next word starts on that confirmed source.

## Non-Goals

- Host-owned inline composition.
- Overlay impersonation of editor text.
- Per-key insertion or replacement.
- Cloud inference.
- Layouts needing keys outside the current 34-position physical-key model.
