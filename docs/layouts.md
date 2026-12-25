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

If a word with one internal punctuation key is missing from the dictionary,
both correction paths can still recognize it. The mapped prefix through that
key must be a complete entry. The letters on each side must independently
favor the secondary layout, and each new three-letter sequence must be at
least as common as the rarest one in the prefix. Automatic correction also
requires the full word to meet the confidence threshold.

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
stopped. **EN** is the exact starting source. Use a recognized automatic
word that switches before its last letter. With the embedded pack use
`ghsd` followed by `bn`. Skip punctuation positions that do not map to letters.
Use Ctrl+Z on Windows or Command+Z on macOS for Undo. Delete means Forward
Delete (Fn+Delete on a compact Mac keyboard). The bar marks the caret.
Use separate fields A and B for focus checks. Never submit test drafts.

| # | Keys | Expected text and source |
|---|---|---|
| 1 | P O R T, Backspace, tap, tap | `por` on EN → secondary text → `por` on the original EN |
| 2 | P O R T, tap, tap | Secondary text → `port` on the original EN |
| 3 | Automatic prefix, pause until switched, remaining keys | Complete word on the secondary source, exactly once |
| 4 | P O R T, Left, Backspace, tap | Secondary text for `po│t`, caret before the last character |
| 5 | P O R T, Left twice, Delete, tap | Same result as row 4 |
| 6 | Same as 5, insert R before tapping | Secondary text for `por│t` |
| 7 | P O R T, tap, Backspace, tap | Secondary text loses its final character, then `por` on EN |
| 8 | Repeat 3, Backspace, tap | Original English key sequence without its last character, on EN |
| 9 | Automatic word containing the comma position immediately right of M | Complete secondary word |
| 10 | Comma, pause, tap, tap | Literal comma → secondary character → original comma and EN |
| 11 | Shift+comma, release Shift, tap twice | Shifted secondary character, then original symbol and EN. Expect apostrophe on the Canadian variants and `<` on US and British – PC. |
| 12 | Shift+P, O R T, tap. Repeat with Caps Lock on and no Shift, then turn it off | Secondary text with the first letter shifted, then the Caps Lock rendering |
| 13 | P O R T, tap, Undo | One Undo restores `port`. Record the resulting source separately. |
| 14 | A 2 B, tap. Then select the whole word and tap | `a2b` on EN, no edit or layout request in either case |
| 15 | P O in A, click B, R T, tap | A stays `po`. Only B converts `rt`. Clicking B immediately after the automatic prefix in A must never write in B. |
| 16 | P O, switch to another EN with the OS shortcut, R T, tap | `port` stays on the newly chosen EN |
| 17 | Canadian variants. Key immediately right of P, E, tap. On Windows separately try AltGr+7 | Composed `ê` stays literal. AltGr gives normal output. Both keep EN. |
| 18 | Windows shortcuts (Alt+Tab, Alt+F, Esc, Right Alt, Alt+click) or macOS Option+E then E on ABC | Native shortcuts, no TypeClaw edits or layout switch |
| 19 | Type the automatic word quickly without pausing in ten fresh fields | Exact secondary word each time. Record any mixed, dropped or repeated characters. |
| 20 | In rich text, type P O R T between bold and italic words separated by spaces, tap, then Undo | Only the word changes. One Undo restores `port` and preserves neighboring styles. |
| 21 | Type `port` 3, 8 and 12 times without spaces in separate fields, then tap twice | Exactly 3, 8 and 12 copies on the secondary source, then the full original on EN. Check both ends and the caret. |
| 22 | Type the prefix rapidly, immediately continue with the remaining keys, then pause. Repeat with a click in B during the pause | First run gives the complete secondary word. On focus change, B stays untouched. |
| 23 | Open a document containing `before port after`, click between R and T, tap twice | Only `port` converts, then returns to the original on the exact starting source. The caret stays before the last letter. |
| 24 | Move into that word with arrows and tap | Same result as a click followed by one tap. No typing or deletion needed. |
| 25 | Select part of a word and tap, then click just before its first letter and tap | Neither tap changes the text or source. |
| 26 | Hold the shortcut, click into a different field, release | No correction in either field. A fresh tap in the new field can convert its own word. |
| 27 | P O R T, tap, remove the starting English source, tap | Only an equivalent remaining map may restore `port`. With no equivalent, keep the secondary text and source. Re-enable the source and repeat in a fresh field without restarting. |
| 28 | After a space, tap | Only the input source changes. |
| 29 | Tap three times after typing `port`. Repeat one position left of the end and then with rapid taps. | Alternating renderings, original caret offset, no stuck selection, menu or duplicate edit. Overlapping taps may coalesce. |
| 30 | Convert in each direction, then press Space and physical P. Repeat without a pause. | The new character matches the destination map and the active source. |
| 31 | In a formatted paragraph, tap at `before por│t after`, then Undo. | Only the middle word changes. Preserve the caret offset and both neighboring styles. |
| 32 | Type two automatic words with a space between them. Repeat with and without a pause. | Both words use the intended layout. No mixed endings or missing characters. |
| 33 | Type the automatic prefix and immediately change tab, window or field. | No late write, selection or source change in the new field. |
| 34 | Type `port`, Left, Forward Delete. Repeat with a final T before tapping. | A tap converts the complete `por` or `port` at the end. |
| 35 | On the built-in pack, tap in `привbn`, then tap again. | First `привіт` on the secondary layout, then `ghsdbn` on the original English source. |

For a failure record the stage, exact starting and ending IDs, and whether
text matched. The optional Windows diagnostics contain codes and numeric
OS metadata only. Short prefixes may normally give no_correction_plan.
No live row is signed off until performed with physical keys in the running
agent. The native probes and test doubles do not establish this.
