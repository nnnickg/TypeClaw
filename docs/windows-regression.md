# Windows typing regression check

## One physical pass

Quit the installed tray agent. Extract the full ZIP. Run `check-editors.cmd`
for each of the six numbered fields. The number labels your local report.
It has no effect on the agent. Use a blank field, your normal config and
physical keys. Leave the console open. No installation is required.

1. Start with **Settings search**, then an unsent **ChatGPT Desktop** draft,
   **Notepad**, and the input, textarea and editable paragraph in
   `windows-fields.html` in **Chrome**. Never press Enter in a draft.
2. Start every row on English. Clear the field and wait two seconds between
   cases. Use a dummy automatic word that normally switches to your secondary
   keyboard. With the built-in pack, press G H S D B N. For manual checks,
   expect the characters at the same physical positions on your chosen keyboard.
3. In Chrome type the automatic prefix and immediately Tab from A to B. Repeat
   switching tab and window. No late write, selection or layout switch should
   affect the new field. Check Alt+Tab, Alt+F and AltGr. In the dummy password
   field `port` plus Left Alt must leave four characters and English.
4. Right-click the test tray icon to stop. The console shows the report and
   local file path. Report each label separately with pass, miss, or first
   failure and the associated stage lines. Stop on lost or misplaced text.
   Clear test drafts and restart the installed agent after the last run.

| Physical keys | Expected result |
| --- | --- |
| Type the automatic word quickly without pausing, several times | Complete word on the secondary source, caret at the end. Unchanged input counts as a miss. A lone suffix, lost characters or a selection are failures. |
| `port`, tap Left Alt three times, waiting for each result | Secondary rendering of `port`, then `port` on the original EN source, then the first result again. Verify the caret stays at the end after each tap. Repeat with rapid taps. Overlapping taps can coalesce. No duplicates, stuck menu or selection. |
| `port`, Backspace, tap Left Alt | Secondary rendering of `por`. Repeat with Left, Delete instead of Backspace. Retyping `t` before the tap converts all of `port`. |
| `port`, Left, Backspace, tap Left Alt | Secondary rendering of `po│t`. Repeat with Left twice, Delete. Retyping `r` before the tap converts `por│t`. The bar marks the caret. |
| `port`, tap Left Alt, wait for the secondary layout, Backspace, tap again | `por` on the original EN source. In a fresh Notepad test Ctrl+Z directly after one conversion should undo that replacement. |

After a correction, press Space then physical P once. Verify the character
from the destination map and the active input source. Repeat after switching
back to English and expect `p`. One key makes a missed switch visible before
another automatic correction can hide it. Also try typing the automatic word,
Space and P quickly without pausing.

Repeat the three taps with the caret one position left of the end.
Run each Chrome field separately so a second-tap failure can be tied to
its provider. If a tap leaves a selection, stop typing and record the stage.
Do not infer the content of an unexpected value from its length.

In the formatted paragraph, replace only the middle word by typing `port`.
Press Left once, then tap Left Alt. Check that only the four letters changed,
the caret stayed before the last letter, and **before** and *after* kept their
formatting. Check Ctrl+Z once. Repeat in a longer draft and with two automatic
words separated by a space. Test both a pause and immediate continuation.
An unchanged draft with `range_edit_unavailable` is an unsupported field.
Record that separately from a successful conversion or an unexpected write.

### Keyboard range checks

Run these tests in disposable fields with the default settings. Set
`TYPECLAW_RANGE_BATCH=0` to compare with the keyboard fallback disabled.
The agent tries one ordered batch of arrow movement, Shift selection, Unicode
input and caret movement when a range writer is unavailable. It also uses
this path for eligible single words in plain UIA fields to avoid calling
`SetValue`. The choice is made before any write. This assumes
ordinary left-to-right navigation. Custom key handling, partial delivery or
a focus change during delivery can produce unintended edits. Input batching
does not provide rollback. Check text, formatting, caret and Undo manually.
For the ignored Chromium test also set `TYPECLAW_SCRATCH_CHROME=1` and leave
the keyboard and mouse idle. A skipped range write fails this experiment.

With the keyboard fallback and scratch profile enabled, `TYPECLAW_SCRATCH_LAYOUT=1` adds two third-word
tests and a single-word test where the first letter precedes observation
and the remaining letters arrive after an idle interval. Set `TYPECLAW_TEST_AUTO` to the same dummy prefix and suffix used
by the physical test. The scratch editor uses the configured language pack
and installed layouts. It receives generated scan codes while the test
calls the correction worker directly, including the manual arm and release
actions. It checks the editor thread layout, the rendered continuation and
the caret, then requests the initial layout while the fixture retains focus.
These checks do not verify physical Alt recognition or the taskbar.

## Reading a stage report

`check-editors.cmd` opts into a fresh `TYPECLAW_STAGE_LOG` file per run.
It groups repeated outcomes by input burst, temporary field number and mode.
Field 0 means the agent could not establish a safe field identity. Each line
gives the last stage reached. A manual arm can produce `ready` before the
release. Only `Confirmed` with `corrected` verifies a replacement and layout.
The separate deduplicated reason list is session-wide. Use the stage report
to attribute a failure. The reports omit text, keys, UI names, clipboard
contents, window handles and timestamps.

| Stage or collision | Meaning |
| --- | --- |
| InputMethod / FieldSafety | Layout-level IMM guard or focused-field safety and composition check |
| ProcessPolicy / OwnerPolicy / Ancestor… / LogRole / TerminalClass | An exclusion or protection check. Only the type of signal is reported. |
| WindowAnchor / SelectionSupport / Caret / Range | Could not verify the focused editor, its selection or the target word |
| SourcePair / Plan / ManualMatch | Source resolution, spelling decision or mismatch between the two manual snapshots |
| TextControl | No base text pattern and no verified Edit or Document role for further discovery |
| TextPattern | No usable text range provider on the focused element |
| RangeSimpleChild / RangeClient / RangeFocus | No independent accessible object for this editor. Parent edits are prohibited. |
| RangeBridge / RangeBridgeIdentity | The focused MSAA object could not be mapped back to the same UIA field. The two interface flags describe only the candidate object. |
| RangeText / RangeEditable / RangeIdentity | Missing IA2 reading or editing interface, or the interfaces have different COM identities. No write. |
| BatchPrepare / BatchDispatch / BatchReadback / BatchCaret | Keyboard fallback. Recheck the range, submit one input batch and verify text, context and caret. Never retry a write. |
| RangeCommit / RangeWrite / RangeReadback | Cross-check the provider offsets and UIA caret, replace one interval, then verify the result and surrounding text |
| ValuePattern / ValueExtent / ValueCompare | No safe setter, target is not the whole field, or the value differs from the word |
| ValueIdentity | A post-write HWND change requires the same root, process, thread, nested windows, UIA element and owner, then a fresh field safety check. Unknown identity stops recovery. |
| ValueDocument / ValueFinal | Check the bounded document and caret, then recheck the exact value after any caret repair. |
| ValueWrite / ValueReadback | One provider call failed or its result could not be confirmed |
| ValuePartial / ValueUnexpected / ValueAppliedAfterError | Observed a prefix, different content, or the expected result despite a provider error. No retry. |
| VerifyEdit / RestoreCaret / LayoutRequest / LayoutConfirm | Text, caret or actual layout verification |
| SelectionTimeout / WriteTimeout / ValueTimeout | Input arrived during preparation, a committed edit or a pending value setter and exceeded its wait budget |

A manual `Plan` failure distinguishes a missing token (`NoToken`), a different
word (`TokenMismatch`), a different caret (`CaretMismatch`), an invalid field
sample (`Snapshot`), and a conversion without a unique mapping (`Ambiguous`).
`ManualMatch` fails earlier if the field or caret changed across the tap.

`edit=verified` records successful text and caret verification independently
of the layout. Compare `requested`, `observed` and `confirmed` on that line
with `next_hkl` on the matching `NextTyping` line. This one-shot sample
uses the first mapped typing key without a shortcut modifier. A standalone
modifier or space cannot consume it. A new switch supersedes an unused sample. For keyboard batches the watch starts at admission,
before UIA readback. `arrival_hkl` is the focused thread layout at hook entry.
`next_hkl` is the layout after input coordination and before passing the key on.
`guard_us` measures time around coordination in microseconds. A key arriving
during a committed batch can wait up to the 150 ms readback budget. Ordinary
typing and native controls do not use this longer collision deadline.
`same_window_during_wait` compares both the focus window and thread. `after_confirmation=false` means the key arrived before the worker
confirmed a switch or the switch never confirmed. Compare `same_hwnd` and
`same_thread` as well. A browser can share these across fields.
`foreground_hkl` samples the foreground window thread on both lines.
`foreground_same_thread` compares it with the focused editor thread.
Only the focused editor layout determines confirmation. `foreground_layout=split`
means the two threads report different active sources. It does not establish
what the taskbar displayed. `continuation=target` or `different` compares the
sampled editor layout to the requested source only if both focus samples
match the editor and the worker confirms the field. Otherwise it is `unverified`.
`same_field_at_read` compares UIA elements on the worker after the hook.
It does not establish field identity at the instant the key arrived. The taskbar
indicator and actual rendered character must be checked visually. For that
test type `port`, tap Left Alt, and immediately press physical P without a
separator so the sample refers to P. An absent sample is unverified.

An optional `class_rule` identifies a fixed terminal policy marker. For example,
`class_rule=shell_container` means an ancestor of a focused editor matched
only the generic shell token, so the agent continued checking the field.
`stage=AncestorClass` with `class_rule=shell` or `class_rule=xterm` means
the class blocked correction. The report never copies the provider's class
string. Check the final stage and result even when the container passed.

To isolate the class rule in Chrome, use the last two fixtures in
`windows-fields.html`. In each, type `port` and tap Left Alt. The ordinary
composer should convert. The embedded prompt fixture must keep `port` and
the original source. Check the marker in each report. A browser that omits
the class from its accessibility tree cannot verify that rule.

In an empty draft or browser field, type `port` on English and tap Left Alt
three times without retyping. Wait for each switch. Check for the secondary
word, then `port`, then the secondary word. Repeat with Left Arrow once
after typing, keeping one character to the right of the caret at each step.

After a whole-field write, `value=Old`, `New`, or `Other` compares the exact
UTF-16 value with the two verified strings. `units` is the length and
`selection` is collapsed, selected or unknown. `waited_for_focus=true`
means the same UIA element temporarily reported no keyboard focus.
`focus_hwnd_changed` and `uia_element_changed` stop the transaction immediately.
An unverified focus, value or selection never authorizes a second write.

The UI Automation value setter requires the entire verified word to equal the
field value. Fields with other content need a verified range writer or the
keyboard fallback. If neither is available, the edit is skipped.
An unchanged word is a miss. A timed-out provider may complete late.
Undo grouping depends on the editor.

## Optional timing in Notepad only

Use the same Windows session, Notepad version, English US source, secondary
keyboard, pack and config. Quit the diagnostic agent. Run `measure.cmd` with
**B**, quit the baseline tray agent, then repeat with **C**. Follow the
scratch tab prompts. Keep both summaries, including failures. For the
built-in pack the test uses G H S D. For a different pack set
`$env:TYPECLAW_TEST_AUTO` in PowerShell before starting `.\measure.cmd`.
Use the switching prefix and remaining keys separated by `+`, as in
`"ghsd+bn"`. Use at most 16 lowercase letters and a prefix whose final letter
occurs only once. Enable a single matching secondary keyboard.

The same external observer measures both executables in Notepad. In the named
scratch tab it samples the final key-down of the automatic prefix or Left Alt
release after `port`. It times the first observation of the expected secondary
text with a collapsed end caret. It also checks the exact secondary keyboard
handle and verifies the final text within the observation window.
It reports nearest-rank p50/p95 in microseconds for successes and the failure
count out of 20 per mode. Keep failures with the results. A lost trigger or
focus aborts the run. This estimate includes polling, scheduling and UI
Automation overhead. A key transition can be observed late. It does not
measure hardware interrupts, rendering time or the other apps.

The hook can wait up to 32 ms during a collision, or up to the 150 ms
transaction budget if the single value write is in flight. Include these
waits in hook timing. Automated checks do not establish physical latency.

## Release evidence

Windows jobs and SHA-256 of TypeClaw-Windows11-x64.zip, checked against the
retained original checksum and the published checksums for later archives.

| Windows build | Checkout | Archive SHA-256 |
| --- | --- | --- |
| [1.3.0 original, superseded](https://github.com/nnnickg/TypeClaw/actions/runs/50514145402/job/155864779446) | `a49aed8d234fb93508acf96dfc1de922a780b812` | `713c2b89e6ae237f0d38a6b214977b2d44664be90e0e34cd8e427612a8f7be6e` |
| [1.3.0 rebuild, B](https://github.com/nnnickg/TypeClaw/actions/runs/50516268289/job/155871362973) | `0d3046294b9cfdda778480430c094ac5001a723e` | `00aa3473acc3687cd893d1c4f6a1f87a853d205d63d8b93894ec9bf009a9bff8` |
| [2.0.0](https://github.com/nnnickg/TypeClaw/actions/runs/50519631322/job/155881867972) | `226d326bfd36cab9b4a07645aed07dc9cf346297` | `5f0501d246193cc06b90beaddd27e126c9f7ef38a1ae04b1003c49b1bd598839` |
| [2.1.0](https://github.com/nnnickg/TypeClaw/actions/runs/50527249028/job/155905541180) | `afc4b8c1aa900dfe29817cde07dc5636fdf40a70` | `719643b925ddddf5fc0863b999bb15b852dee43725171acca41206393de509ca` |

The two 1.3.0 Windows source trees match. To identify a retained copy, use
`Get-FileHash` on its executable. The original hash is
`7ca0265553be54e4acd25bed3ae2c58ab38ea3a52f617474762fc1eb272f691d`
and B is `222568606c90e820efcdb0a1d9cb980ad17a7ef32e0e41758df1f01950bb2aa0`.
The PC's historical binary is unknown. The Windows source at the candidate's
base `778396e` matches 2.1.0.

In 1.3.0 deletion discarded stroke history. In 2.0.0 Backspace pops one
stroke and Delete clears history. Both allow a verified manual conversion of
the full edited word. Automatic conversion still requires matching strokes.
Two independent changes in 2.0.0 introduced failure windows. A stale request
could abandon a native selection during UI Automation validation, allowing the
next characters to replace it. Alt-up could also precede the worker's approval
and drop the tap. These are code findings. Reproducing the symptoms on the
same machine is still required.
