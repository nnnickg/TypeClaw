# Native layout checks

Windows previously retained only the first US handle. macOS compared the current
source against a single pair of IDs and rendered positions using the pack.
Both now classify enabled sources by the two alphabet rows, then render each
physical position using its actual native Shift and Caps Lock layers. The
alphabet must match the pack's 26 letter positions as a set in each case.
Unsupported positions, multi-unit output and dead slots break the token.
A direct accented letter can convert. A multi-key composition without one
corresponding destination stroke stays literal. AltGr and Option chords bypass
conversion. The engine still decides whether punctuation has dictionary evidence.

The most recent exact source in the focused control wins. If it disappears,
only a source with the same four output rows across the 48 probed positions is
eligible. Choose the lowest unsigned HKL on Windows or the earliest registered
equivalent ID on macOS (initial registration by sorted TIS ID). With no
history, a configured enabled Mac preference can break a tie. Otherwise all
candidates must agree. A rejected switch is never retried against the edit.
History is in memory, bounded to 64 source entries. Windows refreshes on
requests and macOS refreshes on enabled-list changes. The hosts validate
focus, original text, selection, and replacement before requesting a switch.
Editors that do not expose the required ranges are skipped.

## One pass on a physical keyboard

Use a blank scratch tab per case, a regular user session and the existing
Russian pack. Disable editor smart quotes for the quote test or skip it.
Run only one TypeClaw agent. Leave all test sources enabled together.

| Host | Editor | English sources | Other source | Tap |
| --- | --- | --- | --- | --- |
| Windows 11 x64 | Notepad | US, second US profile, United Kingdom, Canadian Multilingual Standard | Russian | Left Alt |
| macOS | TextEdit, plain text | ABC, U.S., British – PC, Canadian – CSA | Russian | Option |

Start each row on **each English source**. Type physical positions, without
pasting. Pause after each step so you can record both the exact source and
the visible text. On Windows the [physical observer](windows.md#physical-notepad-check)
checks the first two cases using the focused editor's HKL.

| Physical positions | Expected result |
| --- | --- |
| P O R T, tap, tap again | port → зщке on Russian → port on the exact starting source |
| G J X T, pause, V E | поче on Russian, then почему on Russian |
| H F comma J N F | работа on Russian. The comma position is immediately right of M. |
| Comma alone, pause, tap | Literal comma on the starting source, then б on Russian |
| Shift+comma, release Shift, tap, tap | Б on Russian, then the original symbol and source. The symbol is an apostrophe on both Canadian test variants and < on US and British – PC. |
| Shift+P O R T, tap | Зщке on Russian |
| Caps Lock on, P O R T, tap, Caps Lock off | ЗЩКЕ on Russian |
| P O R T, tap, Ctrl+Z (Windows) or Command+Z (Mac) | One Undo restores port. Record the source separately. |
| A 2 B, tap | a2b, starting source |
| Canadian key immediately right of P, then E, tap | Composed ê remains literal, starting source |
| AltGr+7 on Windows Canadian or Option+E then E on Mac ABC | Normal OS output, starting source. Releasing the modifier must not switch. |
| Type P O in one field, focus another and type R T, tap | No edit of the first field. Only the second field's rt can become ке. |
| Type P O, change to another English source, type R T, tap | port stays literal with the new source |
| P O R T, tap, remove starting English source while on Russian, tap | Only an equivalent remaining map may restore port. With no equivalent keep зщке and Russian. Re-enable the source and repeat in a fresh field without restarting. |

For a failure record the stage, exact starting and ending IDs, and whether
text matched. The optional Windows diagnostics contain codes and numeric
OS metadata only. Short prefixes may normally give no_correction_plan.
No live row is signed off until performed with physical keys in the running
agent. The native probes and test doubles do not establish this.
