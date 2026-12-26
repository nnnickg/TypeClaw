# Automatic correction of newly typed words

macOS acceptance cases. Run each editor independently.
Use a disposable window with two fields A and B in the same process. Start A
empty with a fresh Undo history, English active and Ukrainian secondary. Type
`g h s d b n Space` as individual keys without a manual shortcut. Hold the
automatic edit until Space is part of the pending replacement. Never seed A
with a string or break its Undo group after typing. Give B identical text
and a collapsed caret at offset 7. Keep A focused unless the case says otherwise.

Below, `·` means one Space. Offsets count UTF-16 units from zero. Read both fields,
the active field and its selection directly from the editor after the change
and again after the pending edit has settled. A failed callback alone cannot
prove the editor stayed unchanged. Start each case fresh except U, which follows R.

| ID | Steps | Required result |
|---|---|---|
| R | Allow the automatic replacement of `ghsdbn·` through the delimiter. | A = `привіт·`, caret 7. One delimiter, no selection. |
| U | Immediately after R, invoke native Undo once (Cmd+Z). | A = `ghsdbn·`. Undoing the entire typing burst fails. Record the selection. |
| K | Pause after validation, before writing. Deliver one physical G under English before the provider timeout. If selection is exposed, hold the provider **after** selection takes effect, through the gate timeout. Resume and check for delayed writes. | A = `ghsdbn·g` or `привіт·g`, caret 8. The key survives exactly once. Record whether cancellation reached the writer in time. |
| F | After the last field and caret validation, before writing, focus B at 7 without a keypress. Resume. | Both fields still contain `ghsdbn·`. Focus remains in B at 7. A change to either field fails. |
| C | After authorization, just before the final content check, replace A[0,6) with `planet` programmatically. Preserve the delimiter, focus, caret 7 and input revision. Resume immediately. | A = `planet·`, caret 7. No correction. |
| V | Repeat C, holding the test barrier until the accessibility provider also reports `planet·`. | Same as C. This control distinguishes provider visibility from editor state. |
| S | **Separate stale-write regression.** Repeat C **after** the last content, field and caret checks, immediately before the editor operation. | A = `planet·` at 7. If overwritten, record one native Undo as a diagnostic. Recovery still counts as a failed write. |

B must remain unchanged throughout. Report a missed normal correction separately
from a safe cancellation under contention. Keep physical
keyboard results separate from targeted key events. Record an unreachable
barrier as untested.

## Current regression coverage

The harness also repeats the cases without the delimiter using the manual
engine arm and force calls. This does not simulate a physical Option press.
The formatted checks compare the neighboring colors in AppKit and the bold
and italic elements in Chrome. F and K inject at the first revision check
after authorization. S injects at the second, after the final AX reads.

The Chrome cancellation run also replaces the word with `planet` or inserts
a `g` in A after AX accepts the operation and before the renderer resumes.
Both keep A focused. These are programmatic DOM changes. Check the BARRIER
and CANCEL lines for the two field values and input events. A rejected
callback alone cannot establish safety.

## macOS baseline

Source SHA `6e98deccb41d10921fa67d70a8a7230ef5c036ba`, release configuration,
macOS 27.3 (26C62), Chrome 159.0.8154.113. Five consecutive runs on 2026-12-26
with the local test-only changes below. No production changes. Counts describe
these forced timings only.

| Case | AppKit NSTextView | Chrome textarea | Chrome contenteditable |
|---|---|---|---|
| R | 5/5 `привіт·` | 5/5 `привіт·` | 5/5 `привіт·` |
| U | **0/5** empty, caret 0 | 5/5 `ghsdbn·` selected [0,7) | 5/5 `ghsdbn·` selected [0,7) |
| K, revision advanced | 5/5 `ghsdbn·g` | 5/5 `ghsdbn·g` | 5/5 `ghsdbn·g` |
| K, revision still current | 5/5 `привіт·g` | 5/5 `привіт·g` | 5/5 `привіт·g` |
| F | 5/5 unchanged | 5/5 unchanged | **1/5 unchanged, 4/5 wrote `привіт·` into B** |
| C | 5/5 `planet·` | **2/5 survived, 3/5 overwritten** | **0/5 survived, 5/5 overwritten** |
| V | 5/5 `planet·` | 5/5 `planet·` | 5/5 `planet·` |

In F, B retained focus at 7 and A still held `ghsdbn·`. The four wrong-field
writes all reported `posted false`. In C, each overwrite produced `привіт·`.
One Undo restored `planet·` on both Chrome surfaces. In V, the first AX read
still returned `ghsdbn·` after the DOM had changed in 1/5 textarea and 5/5
contenteditable runs. Waiting for visibility is a diagnostic control only.

### S failed separately on all three surfaces

Each editor showed `planet·` with A focused at 7 at the barrier. All 15 writes
replaced it with `привіт·`. B was unchanged. One native Undo emptied AppKit
in 5/5 runs. Chrome restored `planet·` selected [0,7) in 5/5 runs per surface.
A test starting with prefilled text misses the AppKit Undo failure.

### Scope and reproduction

The harness sends local NSEvent keyDown events to NSTextView and DevTools
keyDown/keyUp events to a disposable Chrome profile. It feeds the same keys
to the release Rust engine with ABC and Ukrainian maps, prepares the edit
against the real AX snapshot and runs the release Swift replacer. Native Undo
uses the editor's Undo manager or Chrome's undo command. The test controls
the revision callback and does not exercise the background agent's event
tap, physical keyboard, global layout switch. K is a
targeted input test. **Hardware K remains unverified.**

The [last AX reads and range write](../macos/Sources/TypeClawKit/EditorCaret.swift#L191)
are separate. C and V run in the authorization callback. F, K and S run in
the following revision callback. Only the first K variant invalidates the
revision. No intermediate selection appeared at the K barrier. From entering
the replacer to observing G in the editor, elapsed time across both variants
was 1.64–4.27 ms in AppKit, 1.85–3.67 ms in textarea and 2.64–4.67 ms in
contenteditable. This includes test IPC. Each case allowed another 200 ms
after completion for delayed effects.

AppKit and textarea used U+0020. Chrome contenteditable stored a trailing
Space as U+00A0, changed it to U+0020 on typing G, and restored U+00A0 before
G when the pending range write landed. K scores one separator and one G.

Run from the repository root with Accessibility access, Node.js and Chrome.
Use the local [acceptance test](../macos/Tests/TypeClawKitTests/AutomaticAcceptanceTests.swift)
and both updated fixtures alongside the SHA above. Expect failing assertions.
Omit `TYPECLAW_TEST_STALE_RANGE` to exclude only S.

```sh
cargo build --release --locked -p typeclaw-ffi
swift build --package-path macos -c release --product TypeClaw
fixture=$(mktemp -d)
swiftc macos/Tests/Fixtures/SelectionEditor.swift -o "$fixture/editor"
for run in 1 2 3 4 5; do
  TYPECLAW_TEST_EDITOR="$fixture/editor" \
  TYPECLAW_TEST_CHROME="/Applications/Google Chrome.app/Contents/MacOS/Google Chrome" \
  TYPECLAW_TEST_AUTOMATIC=1 TYPECLAW_TEST_STALE_RANGE=1 \
    swift test --package-path macos -c release --filter AutomaticAcceptanceTests \
    > "$fixture/run-$run.log" 2>&1 || echo "inspect $fixture/run-$run.log"
done
```

## Chrome cancellation after AX acceptance on v3.4.0

This is a separate timing from F. F moves focus before dispatch. This test
moves focus **after Chrome accepts the range write**, while the renderer
still shows the original text in A and B. Run the opt-in repro from the root
with the updated tests and fixtures on macOS with Accessibility access.

```sh
cargo build --release --locked -p typeclaw-ffi
TYPECLAW_TEST_AX_CANCEL=1 \
TYPECLAW_TEST_CHROME="/Applications/Google Chrome.app/Contents/MacOS/Google Chrome" \
  swift test --package-path macos -c release --filter AutomaticAcceptanceTests.testChromeCancellation
```

1. Type `ghsdbn·` in A. During authorization hold the renderer in one task
   using synchronous requests intercepted by the fixture's private DevTools
   pipe. A JavaScript breakpoint alone still permits native edits.
2. For the pre-dispatch control, call `cancelPending` before authorization
   returns, with A still focused. Otherwise let the [AX call](../macos/Sources/TypeClawKit/EditorCaret.swift#L200)
   return success. The [direct write branch](../macos/Sources/TypeClawKit/TextReplacer.swift#L173)
   must reach the next validity callback before readback.
3. In the same renderer task, record both fields, move focus to B at offset
   7, then record both again and hold. Both must still contain `ghsdbn·`.
   The only event so far must be `focusin` on B.
4. In the post-dispatch cancellation case, call the real
   [cancelPending](../macos/Sources/TypeClawKit/TextReplacer.swift#L87)
   now. In the comparison case only report lost focus to the replacer.
   Release the task, wait 250 ms and check the DOM and events. Neither
   field should change. The test calls cancellation directly to control
   ordering. It does not rely on the timing of the app's focus observer.

Five consecutive runs per editor on Chrome 159.0.8154.113, macOS 27.3,
production source `d369850c1d84570908438f08b2db330e6d7230ee` (v3.4.0).

| Case | textarea | contenteditable |
|---|---|---|
| Normal correction plus Space and one native Undo | 5/5 passed | 5/5 passed |
| Cancel before AX dispatch | 5/5 B unchanged | 5/5 B unchanged |
| Move focus after AX success, no explicit cancellation | 5/5 wrote to B | 5/5 wrote to B |
| Move focus after AX success, cancel before applying | **5/5 wrote to B** | **5/5 wrote to B** |

After dispatch, A retained `ghsdbn·`, B became `привіт·` and both
`beforeinput` and `input` targeted B. TypeClaw reported `posted false`.
Cancellation invalidated TypeClaw's transaction but did not revoke the
accepted operation. The test deliberately fails the four wrong-field
assertions. These controlled runs do not estimate real-world frequency.

## Chrome native write comparison on v3.4.0

The [opt-in comparison](../macos/Tests/TypeClawKitTests/ChromeNativeWriteTests.swift)
uses the same renderer barrier on Chrome 159.0.8154.113. Each run starts
with a fresh pair of identical fields. The test verifies A's AX DOM ID and
gets the replacement from the release engine. Space uses `observeSpace()`
after typing `ghsdbn·`. The manual case types `ghsdbn`, arms the Option
gesture with `armManual()`, captures the editor and calls `forceSwitchLayout()`.
These tests exercise the two engine paths without a hardware Option press
or a global layout switch.

For each path, allow a normal edit, then repeat with Chrome holding the
renderer task. Record the AX result before moving focus to B. Verify both
values and the event trace before releasing the task. A successful write
must affect only A. B must keep its text, focus and caret. An unsupported
operation that leaves both untouched fails the normal correction case.

| Native operation | Focus stays on A | Move to B after dispatch |
|---|---|---|
| Released `AXReplaceRangeWithText` | Correct on both surfaces for both triggers | All four writes went to B |
| `AXValue` | Text changed in A. Contenteditable reset its caret to 0 and emitted no input event | B untouched. A lost a queued character in the additional check below |
| `AXSelectedText` after verifying selection in A | Setter returned success but left the word selected and unchanged | No replacement |
| `AXSelectTextWithCriteria` and `AXTextOperation` | Both returned -25212 and left A unchanged | Neither accepted the replacement |

The `AXValue` control starts with the target occupying the entire field.
After Chrome accepts the write, the fixture inserts one more `g` into A
before moving focus to B. The barrier records the extra character in A.
It disappeared in all four cases when the renderer resumed. Chromium's
[whole-field setter](https://github.com/chromium/chromium/blob/159.0.8154.113/third_party/blink/renderer/modules/accessibility/ax_node_object.cc#L5289-L5322)
takes a new value without a target range.

A separate diagnostic enables the [default-off marker feature](https://github.com/chromium/chromium/blob/159.0.8154.113/ui/accessibility/accessibility_features.cc#L458)
in the disposable test process only. The same marker requests then worked
for both gestures and editors, preserving B's text but moving focus back
to A in all four races. The trace shows `focusin/B`, `focusin/A`, then
`beforeinput/A` and `input/A`. No installed Chrome settings are changed.

Run from the repository root. The two commands intentionally produce
failing assertions for the unsafe or unavailable operations. The first
runs 44 cases. The second runs eight marker cases with the same test binary.

```sh
cargo build --release --locked -p typeclaw-ffi
export TYPECLAW_TEST_CHROME="/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"
export TYPECLAW_TEST_NATIVE=1
swift test --package-path macos -c release --filter AutomaticAcceptanceTests.testChromeNativeWrites
TYPECLAW_TEST_TEXT_OPERATION=1 swift test --package-path macos -c release --skip-build \
  --filter AutomaticAcceptanceTests.testChromeNativeWrites
```
