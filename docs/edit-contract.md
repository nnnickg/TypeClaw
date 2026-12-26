# Verified edits

Both hosts use Rust's `Typing` to plan a correction and confirm its destination.
A reset within the same field can recover a verified word on a manual request.
A changed binding or lost field identity requires fresh input before recovery.
When observation starts partway through a word, a manual request may extend an
exact suffix only if the caret matches, every character maps unambiguously
and the converted suffix agrees with the captured strokes. Automatic edits
and reversals of confirmed edits cannot use this shortcut.

If typing interrupts readback after submission, the old edit expires. A
new automatic proposal needs a longer word in the same field and source.
The editor must show the exact converted prefix followed by the newly
observed letters. Unchanged input never authorizes replaying the write.

The editor can still use the old map after the OS confirms a switch.
Letters arriving on either side of confirmation can extend a converted
prefix. A fresh read must show that exact prefix and the observed strokes
on the old map followed by zero or more on the new one. Already correct
text requires no write. A different field, an unexpected source, expiry
or starting the next word cancels the proposal. A key that produces
punctuation on the old map can continue a word if it produces a letter on
the destination map.

Deferred strokes belong to the submitted edit. A plain space during
confirmation separates the words. If more letters arrive, the previous
word and space must match exactly before the new word can be corrected.
A deferred tail before that space must still be on the old map if a later
key needs repair. Only the current word is eligible. After confirmation
the first letter can request a snapshot without requesting a switch. A
verified previous word and delimiter allow one 5 ms retry for a missing
first letter.
On macOS, cancelling an edit can leave a layout request in flight for up
to 250 ms from dispatch. Only its exact destination can refresh the
binding. That notification cannot revive the cancelled edit.

A manual tap requires a matching field, caret and bounded text sample at
press and release. It can repair one contiguous run from the other map
inside a word or at its end. The prefix must meet the automatic minimum
length. Each letter must belong to exactly one map and convert unambiguously.
Only the complete reading on the prefix layout may be a dictionary word.
A subsequent tap converts the clean word instead of restoring the mixed spelling.

Each edit has one `transaction::Transaction`. Windows drives it on its worker.
Swift uses the same object through the C bridge and schedules reads asynchronously.

1. Recheck the focused field, original word and caret.
2. If the API requires a separate selection, select once and verify it.
3. Consume write permission before calling the editor. Never retry an uncertain write.
4. Verify the replacement. When needed, restore the caret once and verify it.
5. Only a verified edit may commit a correction. Layout confirmation is a separate
   check of the active input source. A layout-only shortcut has no edit transaction.

Only pending observations can be polled. All stages share one deadline. The deadline
prevents further operations after expiry but cannot interrupt a blocking OS call.
Hosts retain responsibility for protected fields, focus identity, input collisions,
range access, native undo and source switching.

On macOS, AppKit shared text editors and Chromium `AXTextArea` elements
use `AXReplaceRangeWithText` when supported. Chromium text areas without
this operation skip correction. A failed range write never falls back to
keyboard injection. The provider
does not combine focus and caret validation with the write. Other providers
can still expose a live selection to incoming input or change focus before
a global event arrives. A timeout cannot guarantee safe cancellation.

## Tests

To exercise the live AppKit path from the repository root on a Mac with
Accessibility access, run the following commands. The disposable window
receives a local keyDown during validation and exercises native Undo,
mid-word restoration and a focus change between identical fields.

```sh
cargo build --release --locked -p typeclaw-ffi
fixture=$(mktemp -d)
swiftc macos/Tests/Fixtures/SelectionEditor.swift -o "$fixture/editor"
TYPECLAW_TEST_EDITOR="$fixture/editor" swift test --package-path macos -c release --filter LiveEditorTests
```

To test Chrome with Node.js on PATH, run the command below. The test
launches a disposable profile, uses a local page and sends key events
through a private DevTools pipe. It inspects both fields after each write.
The last group injects changes after the final AX checks, assuming the input
revision still looks current. A range edit can land at its original offset
in this interval even if the caret moves.

```sh
TYPECLAW_TEST_CHROME="/Applications/Google Chrome.app/Contents/MacOS/Google Chrome" \
  swift test --package-path macos -c release --filter ChromiumEditorTests
```

### Same-length overwrite repro

After compiling the AppKit fixture above, run the following opt-in test.
It deliberately fails on affected providers. The final input-revision callback
pauses the write after the last AX read. The editor changes `ghsdbn` to
`planet`, keeps the same field and leaves the caret collapsed at UTF-16
offset 6. The assertion requires `planet` to survive. AppKit NSTextView,
Chrome textarea and Chrome contenteditable all accepted the stale range
write and showed `привіт` instead. A successful readback of `привіт`
cannot establish which text was overwritten.

```sh
TYPECLAW_TEST_STALE_RANGE=1 TYPECLAW_TEST_EDITOR="$fixture/editor" \
  TYPECLAW_TEST_CHROME="/Applications/Google Chrome.app/Contents/MacOS/Google Chrome" \
  swift test --package-path macos -c release --filter '(LiveEditorTests|ChromiumEditorTests)'
```

[Shared scenarios](edit-contract.tsv) run through the Windows flow and the Swift
replacer. Each observation string uses `p` for pending, `c` for confirmed and
`x` for invalid. A dash skips restoration. The final columns count writes,
restorations and permission to proceed to the layout switch.

Set `TYPECLAW_STAGE_LOG` to a file path to opt into Windows stage diagnostics.
On macOS a nonempty value enables replacement diagnostics in unified logging.
The transaction result reports edit verification independently of source confirmation.

These scenarios cannot prove how a particular provider handles real keyboard
input. Check repeated toggles, continued typing, focus changes, surrounding text,
caret and Undo in each target editor. Windows range batching is on by default.
Set `TYPECLAW_RANGE_BATCH=0` to disable it. Measure hook and complete correction
latency separately. The Chrome fixture's worker timing excludes the physical hook.

On Windows, set `TYPECLAW_TIMINGS` to a new file path and quit normally to
flush aggregate histograms. Use `physical_down` for the physical key-down
budget, including collision waits. The broader `hook` metric includes key
releases and injected events. Compare `confirmed` alongside failures, stale
requests and queue drops when evaluating end-to-end latency.
