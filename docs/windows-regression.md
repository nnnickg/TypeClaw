# Windows typing regression check

Use the same Windows 11 session, Notepad version, English US source, secondary
keyboard, pack and config for both builds. No installation is needed. Right-click
the tray icon to quit before switching builds. Use dummy text in scratch fields.

Choose a word that triggers automatic correction before its final letters.
For the built-in pack, press G H S D, pause until the layout changes, then B N.
For another pack, set `$env:TYPECLAW_TEST_AUTO` in PowerShell before starting
`.\measure.cmd`. Use your own lowercase English switching prefix and remaining
letters separated by `+` (built-in example `"ghsd+bn"`, up to 16 letters total).
The last letter of the prefix must occur only once in the prefix. Keep one
matching secondary keyboard enabled. The observer derives expected characters
from that keyboard.

## One physical pass

1. Extract the entire artifact. Run `measure.cmd` and choose **B**. Use the newly
   titled Notepad tab. Follow the prompts with physical keys. After each sample,
   press Ctrl+A, Backspace, restore the starting English layout and wait for READY.
   Keep both summary lines. Quit the tray agent and repeat with **C**.
2. Leave C running. Repeat the rows below in blank Notepad, Chrome (open
   `windows-fields.html` for input, textarea and editable paragraph), an unsent
   ChatGPT Desktop draft and Settings search. Clear each field between rows.
   Start each row in EN. Never press Enter in the draft. Record any skipped
   field or failure, including the first unexpected text, selection or layout.
3. In Chrome type the switching prefix and immediately Tab from A to B, then repeat switching
   tab and window. Neither field may receive a late write or retain a new selection.
   Alt+Tab, Alt+F and AltGr should work normally. In the dummy password field
   `port` + Left Alt must leave four characters and EN. Clear the test fields
   and quit the candidate. Restart the installed agent if wanted.

| Physical keys | Expected result |
| --- | --- |
| Type the automatic word quickly without pausing, several times | Complete word on the secondary source, caret at the end. Unchanged input counts as a miss. A lone suffix, lost characters or a selection are failures. |
| `port`, tap Left Alt, pause, tap again | Secondary rendering of `port`, then `port` on the original EN source. Repeat with rapid taps. Overlapping taps can coalesce. No duplicates, stuck menu or selection. |
| `port`, Backspace, tap Left Alt | Secondary rendering of `por`. Repeat with Left, Delete instead of Backspace. Retyping `t` before the tap converts all of `port`. |
| `port`, Left, Backspace, tap Left Alt | Secondary rendering of `po│t`. Repeat with Left twice, Delete. Retyping `r` before the tap converts `por│t`. The bar marks the caret. |
| `port`, tap Left Alt, wait for the secondary layout, Backspace, tap again | `por` on the original EN source. In a fresh Notepad test Ctrl+Z directly after one conversion should undo that replacement. |

## Timing and limitations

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

An arriving key can cancel a selection before dispatch. The hook waits up to
32 ms on collision for cleanup or a committed edit. A stalled provider can
outlast that wait. Multi-character delivery in a web field is not atomic.
Report partial edits, outstanding selections and `selection_timeout` if seen.
No automated check here certifies physical input or latency.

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
