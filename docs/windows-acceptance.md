# Windows 11 physical keyboard check

Use disposable documents. The generic editor path can leave a selection or a
partial word if a provider stops accepting input. Stop on the first lost,
repeated or misplaced character. Do not test with sensitive data.

1. Keep the existing Russian pack and `secondary = "ru"`. Enable one Russian
   keyboard plus English US, English Canada with the US keyboard, United Kingdom
   and Canadian Multilingual Standard together. Quit the old tray agent.
2. With the **release** ZIP, start `typeclaw-windows.exe` and open a blank
   Notepad document. Run all rows manually. Use the input menu for visible
   layout names and mark indistinguishable handles unverified.
   With the separate **test** ZIP, run `run-check.cmd` instead. It starts a
   temporary agent, displays the focused thread's keyboard handle (HKL) in a
   second console and opens a scratch Notepad tab. Leave both consoles visible.
   It leaves the installation, configuration, packs and startup shortcut alone.
3. In the test build, use Win+Space to identify each starting HKL. **EN** below means that exact
   handle, even when two entries produce the same characters. **RU** means the
   Russian HKL. Follow the Notepad prompts first. The observer checks rows 1–3
   for every recognized English source. Record a missing source as a failure.
4. Run the remaining rows in Notepad and all rows in each other field below,
   starting each row empty on each EN. Type physical keys, without pasting.
   Pause after each tap or correction. **Tap** means press and release Left Alt
   alone. The bar in a result marks the caret. Check the current HKL while the
   field still has focus. Record any menu activation.

| # | Keys | Expected text and source |
|---|---|---|
| 1 | P O R T, Backspace, tap, tap | `por` EN → `зщк` RU → `por` EN |
| 2 | P O R T, tap, tap | `зщке` RU → `port` EN |
| 3 | G J X T, pause until switched, V E | `поче` RU → `почему` RU, exactly once |
| 4 | P O R T, Left, Backspace, tap | `po│t` EN → `зщ│е` RU |
| 5 | P O R T, Left twice, Delete, tap | `po│t` EN → `зщ│е` RU |
| 6 | Same as 5, insert R before tapping | `por│t` EN → `зщк│е` RU |
| 7 | P O R T, tap, Backspace, tap | `зщке` RU → `зщк` RU → `por` EN |
| 8 | Repeat 3, Backspace, tap | `почем` RU → `gjxtv` EN |
| 9 | H F comma J N F, pause | `работа` RU. Use the key immediately right of M. |
| 10 | Comma, pause, tap, tap | `,` EN → `б` RU → `,` EN |
| 11 | Shift+comma, release Shift, tap twice | Original symbol EN → `Б` RU → original symbol EN. Expect apostrophe on Canadian Multilingual, < on US and UK. |
| 12 | Shift+P, O R T, tap. Repeat with Caps Lock on and no Shift, then turn Caps Lock off | `Зщке` RU, then `ЗЩКЕ` RU |
| 13 | P O R T, tap, Ctrl+Z | One Undo restores `port`. Record the resulting HKL separately. |
| 14 | A 2 B, tap. Then select the whole word and tap | `a2b` EN, no edit or layout request in either case |
| 15 | P O in A, click B, R T, tap | A stays `po`. B alone becomes `ке` RU. Also click B immediately after G J X T in A. No write in B. |
| 16 | P O, switch to another EN with Win+Space, R T, tap | `port` stays on the newly chosen EN |
| 17 | Canadian Multilingual only. Key immediately right of P, E, tap. Separately AltGr+7 | Composed `ê` stays literal. AltGr gives normal output. Both keep EN. |
| 18 | Alt+Tab away and back, Alt+F, Esc, Right Alt, Alt+click | Native shortcuts, no TypeClaw edits or layout switch |
| 19 | Type G J X T V E continuously ten times in fresh fields | Exactly `почему` RU each time. Record any mixed, dropped or repeated characters. |
| 20 | In rich text, type P O R T between bold and italic words separated by spaces, tap, then Ctrl+Z | `зщке` RU, neighbors and styles unchanged, one Undo restores `port` |
| 21 | Type `port` 3, 8 and 12 times without spaces in separate fields, then tap twice | Exactly 3, 8 and 12 copies of `зщке` RU, then the full original EN. Check both ends and the caret. |
| 22 | Type G J X T rapidly, immediately continue V E, then pause. Repeat with a click in field B during the pause | First run gives `почему` RU. On focus change, B stays untouched. |

## Physical results

No physical Windows session was available when this candidate was built.
Record each field separately. Use another tab or document as B where needed.
Use [windows-fields.html](windows-fields.html) directly in each browser.

| Application | Field | Physical status |
|---|---|---|
| Notepad | Windows 11 document | Unverified |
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

For negative checks use dummy P O R T and tap, then G J X T. Expect normal app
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
