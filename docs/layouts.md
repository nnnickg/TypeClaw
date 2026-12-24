# Native layout checks

Windows previously retained only the first US handle. macOS compared the current
source against a single pair of IDs and rendered positions using the pack.
Both now classify enabled sources by the two alphabet rows, then render each
physical position using its actual native Shift and Caps Lock layers. The
alphabet must match the pack's 26 letter positions as a set in each case.
Unsupported positions, multi-unit output and dead slots break the token.
A direct accented letter can convert. A multi-key composition without one
corresponding destination stroke stays literal. AltGr and Option chords bypass
conversion.

A punctuation key can produce a letter on the other layout. For a trailing
run of such keys, the shared engine compares the full mapping with completed
words followed by literal punctuation. When a complete reading meets the
minimum word length, shorter readings below that minimum drop out of the
comparison. A close score keeps automatic correction
off for that reading. An explicit tap uses the physical mapping in a tie.
Literal punctuation does not count toward the minimum word length.
A literal ending can include Unicode punctuation such as an ellipsis.
An all-caps word supplies the case for a punctuation key only when the native
map agrees on the same letter. A tap again reverses the confirmed edit.

For a manual tap, the verified text and caret determine the edit range.
Clicking, navigating and deleting cancel pending work. A new tap uses the
same rules in each case. Brackets, parentheses and paired quotation marks
can separate words without spaces. A symbol that maps to a letter stays
in a plausible whole word. For mixed case with unknown Caps Lock state,
both readings must produce the same replacement.

Literal punctuation to the right of the caret stays outside the edit.
For ambiguous separators between words, the engine requires a Unicode word
boundary and complete dictionary readings on both sides, each meeting the
configured minimum word length. Uncertain splits, conflicting mappings and
changed editor snapshots cancel the edit. Automatic correction never expands
a partial match.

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

Use a blank scratch tab for each case and run only one TypeClaw agent.
Keep all test sources enabled together. Use the secondary keyboard that
matches your configured pack. Turn off smart quotes for the quote test or
skip that row.

| Host | Editor | English sources | Tap |
| --- | --- | --- | --- |
| Windows 11 x64 | Notepad | US, second US profile, United Kingdom, Canadian Multilingual Standard | Left Alt |
| macOS | TextEdit, plain text | ABC, U.S., British – PC, Canadian – CSA | Option |

Start each row on **each English source**. Use physical keys. Pause after each
step to record the exact source and visible text. To determine expected text,
try the same physical positions with the secondary keyboard active and TypeClaw
stopped. Choose an [automatic test word](windows-acceptance.md) for your pack.
Only run punctuation cases for positions your pack maps to letters.

| Physical positions | Expected result |
| --- | --- |
| P O R T, tap, tap again | Secondary rendering, then `port` on the exact starting source |
| Open a document containing `before port after`, click between R and T, tap twice | Only `port` converts, then returns to the original on the exact starting source. The caret stays before the last letter. |
| Move into that word with arrows and tap | Same result as a click followed by one tap. No typing or deletion needed. |
| Select part of a word and tap, then click just before its first letter and tap | Neither tap changes the text or source. |
| Hold the shortcut, click into a different field, release | No correction in either field. A fresh tap in the new field can convert its own word. |
| Automatic prefix, pause until switched, remaining keys | Complete word on the secondary source |
| Word containing a punctuation position | Correct word on the secondary source. The comma position is immediately right of M. |
| Comma alone, pause, tap | Literal comma, then the character at that position on the secondary source |
| Shift+comma, release Shift, tap, tap | Shifted secondary character, then original symbol and source. Check apostrophe on the Canadian variants and < on US and British – PC. |
| Shift+P O R T, tap | Secondary rendering with the first position shifted |
| Caps Lock on, P O R T, tap, Caps Lock off | Secondary rendering with Caps Lock |
| P O R T, tap, Ctrl+Z (Windows) or Command+Z (Mac) | One Undo restores `port`. Record the source separately. |
| A 2 B, tap | `a2b`, starting source |
| Canadian key immediately right of P, then E, tap | Composed ê remains literal, starting source |
| AltGr+7 on Windows Canadian or Option+E then E on Mac ABC | Normal OS output, starting source. Releasing the modifier must not switch. |
| Type P O in one field, focus another and type R T, tap | Only the second field’s `rt` can change. |
| Type P O, change to another English source, type R T, tap | `port` stays literal with the new source |
| P O R T, tap, remove the starting English source, tap | Only an equivalent remaining map may restore `port`. With no equivalent, keep the secondary text and source. Re-enable the source and repeat in a fresh field without restarting. |

For a failure record the stage, exact starting and ending IDs, and whether
text matched. The optional Windows diagnostics contain codes and numeric
OS metadata only. Short prefixes may normally give no_correction_plan.
No live row is signed off until performed with physical keys in the running
agent. The native probes and test doubles do not establish this.
