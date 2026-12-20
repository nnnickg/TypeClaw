# Architecture

## Shared editor contract

Both hosts use the [Rust timing rules](../crates/typeclaw-core/src/edit.rs).
A manual request or ordinary typing waits 15 ms. Automatic requests wait
80 ms when keys are less than 60 ms apart. If another letter arrives before
selection, both hosts rescore the complete token on the original source.
Both hosts drive the same [Rust typing session](../crates/typeclaw-core/src/typing.rs).
It binds a field identity to an exact source pair and tracks the pending
replacement, edits and caret offset. A manual toggle after an edit uses the
verified full word. Only a confirmed edit and source switch authorize a
reverse toggle. Changing field or source invalidates the plan.

An edit requires the same focused field, source, caret and word. Request
selection once, confirm it, write once per operation, verify the result and
restore a mid-word caret before requesting the destination layout. A delayed
provider permits bounded reads of the exact previous state. Unexpected text,
focus changes or stale input stop the transaction. Never repeat a write.

macOS uses Accessibility and Unicode events. Windows uses UI Automation,
native Edit messages or Word ranges. The generic [Windows adapter](windows.md#limits-and-privacy)
requires a writable value whose entire field matches the verified word.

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
6. Boundaries such as space, unambiguous punctuation, return, tab, escape,
   focus loss, and app switch reset the observed token.
7. Rust updates token candidates, scoring cache, current layout, captures a
   pending replacement snapshot for switch actions, and returns an
   `ObservationAction`.
8. Swift schedules an automatic correction after 15 ms, or 80 ms when the
   preceding keys were less than 60 ms apart. A new key before the editor
   transaction starts can resume the same token on its original layout.
9. Swift verifies the focused field, whole word and insertion point. It
   requests selection once, waits for the matching range and posts Unicode
   once. Some editors acknowledge selection before exposing the new range.
   Only reads may repeat while the exact prior state remains visible.
10. The agent checks the inserted text and restores a mid-word caret before
    selecting the destination input source. A focus change, unexpected range
    or timeout cancels the remaining steps.

Standalone Option is the exception: Swift treats the modifier-only press/release
as a TypeClaw command, calls `force_switch_layout()`, consumes the replacement
snapshot captured by that call when one exists, and switches the real input
source.

## Non-Goals

- Host-owned inline composition.
- Overlay impersonation of editor text.
- Per-key insertion or replacement.
- Cloud inference.
- Layouts needing keys outside the current 34-position physical-key model.
