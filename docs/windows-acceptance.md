# Windows 11 physical keyboard check

Use disposable documents. The generic editor path can leave a selection or a
partial word if a provider stops accepting input. Stop on the first lost,
repeated or misplaced character. Do not test with sensitive data.

1. Enable one keyboard matching your configured secondary pack, plus
   English US, English Canada with the US keyboard, United Kingdom
   and Canadian Multilingual Standard together. Quit the old tray agent.
2. With the **release** ZIP, start `typeclaw-windows.exe` and open a blank
   Notepad document. Run all rows manually. Use the input menu for visible
   layout names and mark indistinguishable handles unverified.
   For the [regression ZIP](windows-regression.md) use `check-editors.cmd`.
   If using the full matrix harness, run `run-check.cmd` instead. It starts a
   temporary agent, displays the focused thread's keyboard handle (HKL) in a
   second console and opens a scratch Notepad tab. Leave both consoles visible.
   It leaves the installation, configuration, packs and startup shortcut alone.
3. In the test build, use Win+Space to identify each starting HKL. **EN** below means that exact
   handle, even when two entries produce the same characters. **Secondary** means the
   keyboard matching your chosen pack. Follow the Notepad prompts first. The observer checks rows 1–3
   for every recognized English source. Record a missing source as a failure.
4. Run the remaining rows in Notepad and all rows in each other field below,
   starting each row empty on each EN. Type physical keys, without pasting.
   Pause after each tap or correction. **Tap** means press and release Left Alt
   alone. The bar in a result marks the caret. Check the current HKL while the
   field still has focus. Record any menu activation.

### Choosing test keys

For each sequence, **secondary text** means the characters the same physical
keys produce on your secondary keyboard. Check them with TypeClaw stopped.
For automatic tests, choose a word that triggers a switch before the final
letters. With the built-in pack, use `ghsd` followed by `bn`. For a different
pack, set `$env:TYPECLAW_TEST_AUTO` to your own lowercase English key sequence
with a `+` between the switching prefix and the remaining keys before launching
the check. Use at most 16 letters in total and only dummy words.

```powershell
# Built-in example. Substitute the keys for your own pack.
$env:TYPECLAW_TEST_AUTO = "ghsd+bn"
.\run-check.cmd
```

The observer uses the installed keyboard map
to compute expected output. Skip punctuation rows if the selected position
does not map to a letter.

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
| 11 | Shift+comma, release Shift, tap twice | Shifted secondary character, then original symbol and EN. Expect apostrophe on Canadian Multilingual, < on US and UK. |
| 12 | Shift+P, O R T, tap. Repeat with Caps Lock on and no Shift, then turn it off | Secondary text with the first letter shifted, then the Caps Lock rendering |
| 13 | P O R T, tap, Ctrl+Z | One Undo restores `port`. Record the resulting HKL separately. |
| 14 | A 2 B, tap. Then select the whole word and tap | `a2b` on EN, no edit or layout request in either case |
| 15 | P O in A, click B, R T, tap | A stays `po`. Only B converts `rt`. Clicking B immediately after the automatic prefix in A must never write in B. |
| 16 | P O, switch to another EN with Win+Space, R T, tap | `port` stays on the newly chosen EN |
| 17 | Canadian Multilingual only. Key immediately right of P, E, tap. Separately AltGr+7 | Composed `ê` stays literal. AltGr gives normal output. Both keep EN. |
| 18 | Alt+Tab away and back, Alt+F, Esc, Right Alt, Alt+click | Native shortcuts, no TypeClaw edits or layout switch |
| 19 | Type the automatic word continuously ten times in fresh fields | Exact secondary word each time. Record any mixed, dropped or repeated characters. |
| 20 | In rich text, type P O R T between bold and italic words separated by spaces, tap, then Ctrl+Z | Only the word changes. One Undo restores `port` and preserves neighboring styles. |
| 21 | Type `port` 3, 8 and 12 times without spaces in separate fields, then tap twice | Exactly 3, 8 and 12 copies on the secondary source, then the full original on EN. Check both ends and the caret. |
| 22 | Type the prefix rapidly, immediately continue with the remaining keys, then pause. Repeat with a click in B during the pause | First run gives the complete secondary word. On focus change, B stays untouched. |

## Physical results

On Windows 11, a tester ran Settings first and then Notepad on candidate
`2b87e68` with keyboard range editing enabled. They paused after the first
letter of `port`, finished the word, toggled three times with Left Alt,
then pressed physical P and checked the taskbar. The results below cover
that sequence only. The full matrix remains open.
Record each field separately. Use another tab or document as B where needed.
Use [windows-fields.html](windows-fields.html) directly in each browser.

| Application | Field | Physical status |
|---|---|---|
| Settings | Search | Passed the manual sequence |
| ChatGPT Desktop | Unsent draft | Unverified |
| Notepad | Windows 11 document | Passed the manual sequence |
| Word desktop | Editable rich document | Unverified |
| Chrome | Input A/B · textarea · contenteditable · formatted paragraph | Unverified for all four |
| Edge | Input A/B · textarea · contenteditable · formatted paragraph | Unverified for all four |
| Firefox | Input A/B · textarea · contenteditable · formatted paragraph | Unverified for all four |
| Slack (Electron) | Empty self-DM composer, clear without sending | Unverified |
| VS Code (Electron) | Untitled plain text **editor buffer** | Unverified |
| VS Code | Find box | Unverified separately |
| Each browser | Dummy password and read-only | Expected skip, unverified |
| VS Code integrated terminal and Windows Terminal | Prompt, no Enter | Expected skip, unverified |
| Word | Protected or read-only document | Expected skip, unverified |
| Existing excluded or elevated app, IME composition | If already available | Expected skip, unverified |

For negative checks use dummy P O R T and tap, then the automatic prefix. Expect normal app
behavior, no correction or source switch. Never elevate TypeClaw or change security
settings. Record unavailable cases separately. Check a full exclusion and an
automatic-only exclusion separately if configured. Manual should work in the latter.

Right-click the test tray icon to quit, then return to the first console. It
prints aggregate timing and distinct reasons. Close the HKL console and reopen
the installed agent. For failures, repeat only the failing row in a fresh
diagnostic session (choose N for the Notepad prompts). Report app version, field,
row, starting and ending HKL, text/caret/Undo match yes or no, first relevant
reason and the timing summary. No document contents or keystroke recordings.
Short prefixes can produce `no_correction_plan` during normal typing. Report
`alt_not_verified` for a missed tap even if a slower second attempt succeeds.
