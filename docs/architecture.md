# Architecture

TypeClaw observes physical key positions from a listen-only macOS event tap. The active input source and editor insert the original key. Rust proposes a word conversion. Swift verifies and applies that conversion through the editor, then asks macOS to select the destination input source.

```mermaid
flowchart LR
    Key[Physical input] --> Editor[macOS and editor insert the key]
    Key --> Tap[Listen-only event tap]
    Tap --> Delivery[InputDelivery captures revision and arrival]
    Delivery --> Agent[Swift agent on main]
    AX[Accessibility focus and policy workers] --> Agent
    Agent --> FFI[C ABI]
    FFI --> Typing[Rust Typing session]
    Typing --> Engine[Rust layout maps and scoring]
    Typing --> Plan[Verified word and caret plan]
    Agent --> Sample[Bounded editor sample]
    Sample --> Plan
    Plan --> Write[Swift editor transaction]
    Write --> Editor
    Write --> TIS[Select and confirm macOS input source]
    TIS --> Agent
```

## Ownership

| Component | Responsibility |
| --- | --- |
| [macOS agent](../macos/Sources/TypeClawAgent/main.swift) | Launch and permissions, CGEvent tap, application and field lifecycle, gesture recognition, edit scheduling, input-source confirmation and recovery. |
| [InputDelivery](../macos/Sources/TypeClawKit/InputDelivery.swift) | Transfers keycode, flags and arrival time to main. Invalidates edit authority on new input before main handles it. Drops old focus epochs and caps or expires backlogs. |
| [FocusLookup](../macos/Sources/TypeClawKit/FocusLookup.swift), [AccessibilityActivation](../macos/Sources/TypeClawKit/AccessibilityActivation.swift), [AccessibilityRefresh](../macos/Sources/TypeClawKit/AccessibilityRefresh.swift) | Discover the owner and focused element. Publish cached host policy. Request accessibility flags only after both focus queries report missing focus. Revalidate against focus, source and input generations. |
| [EditorCaret](../macos/Sources/TypeClawKit/EditorCaret.swift), [TextReplacer](../macos/Sources/TypeClawKit/TextReplacer.swift) | Read bounded UTF-16 samples, select a provider write route, check focus and text, submit a single write, verify text and restore the caret when needed. |
| [KeyboardSource](../macos/Sources/TypeClawKit/KeyboardSource.swift), macOS `InputSourceSwitcher` | Read native keyboard source IDs and translation tables via TIS and build the source pair. Request a real source switch and report the observed source. |
| [typeclaw-core](../crates/typeclaw-core/src) | `engine`/`score` classify English and secondary candidates from physical positions. `sources` binds native maps and identities. `typing` plans corrections and tracks overlapping keys. `edit` resolves word/UTF-16 ranges and timing. `transaction` controls one-shot side effects and readback. |
| [typeclaw-ffi](../crates/typeclaw-ffi/include/typeclaw.h) | Owns the engine and typing session behind opaque C handles. An observation returns a tag and layout. Prepare, readback and source confirmation cross the C ABI explicitly. |
| [typeclaw-host-config](../crates/typeclaw-host-config/src/lib.rs) | Resolves TOML, paths, language pack, source IDs and policy. Secure/terminal/fully disabled surfaces bypass both modes. `disable_auto_bundle_ids` allows manual conversion. |
| [typeclaw-cli](../crates/typeclaw-cli/src/main.rs), [typeclaw-data](../crates/typeclaw-data/src/main.rs) | CLI prediction, replay, evaluation and pack management. Data tooling compiles dictionaries, prefix indexes and n-grams. Release agents embed English and Ukrainian. Local packs can replace the secondary data. |

## Input and editing

1. The listener returns the original event. Swift handles metadata on main and uses cached field policy plus live secure-input and source checks. AX discovery and observer registration run on workers. Notification delivery, some focus checks, transaction stages and TIS calls still run on main.
2. In automatic mode Rust tracks the token, scores both maps and queues a proposal. It uses 15 or 80 ms based on completion evidence and typing cadence. Plain Space can finish a queued proposal after 2 ms when the sample verifies the word and delimiter. These are correction waits after original input delivery.
3. A standalone Option press arms a bounded read and release requests a conversion after 15 ms. An intervening click, key or changed context can cancel it. The read scheduled on press may complete after release. The eventual edit sample must match it. Rust can resolve a pre-existing word at a verified caret using the native maps and restore the original offset. Empty eligible fields have a layout-only path.
4. Swift and Rust prepare a verified transaction for the field, original word, range, caret, source and input revision. Chromium `AXTextArea` and AppKit shared text editors can use `AXReplaceRangeWithText`. Other eligible paths use a verified selection followed by tagged Unicode events. Provider acceptance and confirmed readback are separate. An uncertain write is never repeated.
5. After readback and any caret restoration, TypeClaw requests the real destination once. Confirmation can take up to 250 ms. Rust handles a narrowly verified tail of keys that overlapped the switch, including a Space boundary. See [the edit contract](edit-contract.md) for cancellation and recovery rules.

## Release history

| Release | Change |
| --- | --- |
| v1.x | The public macOS host used pass-through observation after experiments with owned composition and overlays. v1.2.7 added the experimental Windows host. v1.3.0 moved to native source maps. |
| v2.x | Shared Rust typing and edit-transaction state. v2.3.0 added existing-word conversion at the caret. |
| v3.2.x | Reworked caret boundaries and recovered more missing or delayed focus observations. |
| v3.3.x | Added recovery for input overlapping submission and source confirmation. |
| [v3.4.0](https://github.com/nnnickg/TypeClaw/releases/tag/v3.4.0) | Adopted AppKit and Chromium range writes. |
| [v3.5.0](https://github.com/nnnickg/TypeClaw/releases/tag/v3.5.0) | Removed the Windows host, retried timed-out focus subscriptions and tightened revision checks around AX reads. Release notes document wrong-field and stale-range risk. |
| [v3.5.1](https://github.com/nnnickg/TypeClaw/releases/tag/v3.5.1) | Starts field discovery before focus subscriptions are ready, batches AX policy reads, recovers early letters and measures cadence from tap arrival. |

## Reliability and latency

- macOS Accessibility validates a range in separate calls from the write. Chrome can accept a write, change focused fields, and then apply the write to the new field. Cancellation and readback cannot revoke the accepted operation. The stored experiments also reproduce same-length stale overwrites in AppKit and Chrome, and incorrect Undo grouping in AppKit. See [live acceptance](automatic-acceptance.md) and [the stale range repro](edit-contract.md#same-length-overwrite-repro).
- A fresh disposable run on the current tree reproduced the Chrome failure for textarea and contenteditable with both Space and Option. The other field changed in all eight focus-race cases, and the newer text in the original field was overwritten in all four stale-text cases. In the AppKit fixture both stale edits overwrote newer text and Space correction merged with typing in Undo. These are controlled fixtures and do not estimate real-world failure rates.
- Three latency measures matter independently. **Key-to-visible** measures the original character in the app with the agent off and on. **Observer latency** covers tap delivery, queue wait and Swift/Rust work. **Correction latency** covers delay, sample, edit, caret and real source confirmation. `processKey` starts on main after dispatch. It cannot measure key-to-visible latency.
- A release-build benchmark of 30,000 first-letter calls through the Swift wrapper and Rust with native ABC/Ukrainian mappings measured 0.709 µs at p99. It excludes the tap, queue, AX, TIS and app rendering. On the installed v3.5.0 agent, a four-hour timing log sampled AX refreshes up to 390.6 ms and `processKey` up to 4.59 ms. The log is thresholded and has no app paint observations. It cannot establish p99 or attribute a visible stall to ChatGPT.
- The default CI suite checks logic and build artifacts. Live tests are opt-in. The disposable Chrome race fixture forces renderer accessibility. Test cold discovery separately with Chrome's normal startup settings, and exercise the real keyboard in the target apps. See the [host matrix](host-test-matrix.md).

## Product direction

1. Keep the listen-only tap, the Rust planner and real source switching. Verify first-letter visibility before adding more focus or timing logic. The [operator runbook](operator-runbook.md#logs) describes the separate timing probes.
2. For native Chrome support, the writer needs to compare document/frame, field, caret and expected old text inside the renderer at commit. The exposed AX candidates in [live acceptance](automatic-acceptance.md#chrome-native-write-comparison-on-v340) fail that contract. A renderer-local experiment on Chrome 159.0.8154.113 corrected both fixtures, preserved the caret and restored the old text with one Undo in four baseline cases. It refused all 12 changed-focus, changed-text and moved-caret cases. The experiment used JavaScript `execCommand('insertText')` in a disposable page, emitted `input` but omitted `beforeinput`, and did not test framework-controlled content or the native agent. It demonstrates the validation boundary. The native feature requires a browser API with that contract or a Chromium change that exposes one. Treat the address bar and desktop ChatGPT as separate providers. [MDN editing API notes](https://developer.mozilla.org/en-US/docs/Web/API/Document/execCommand)
3. Qualify native-app writers independently. InputMethodKit can be evaluated with a small prototype if the product can own an input source. Existing-word replacement, formatter behavior and Undo each need verification with real editors. Require correct manual and automatic edits, exact caret/source, one-step Undo, surrounding text preservation and zero wrong-field or stale writes in supported surfaces.
