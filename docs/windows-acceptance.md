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
4. Run the remaining [shared keyboard checks](layouts.md#one-pass-on-a-physical-keyboard)
   in Notepad and all applicable rows in each other field. Check the current HKL
   while the field still has focus. Record any menu activation.

### Choosing test keys

For an external pack, set `$env:TYPECLAW_TEST_AUTO` to a lowercase English key sequence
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

## Fields to verify

This is a test plan. Record the build, source and outcome for each run.
A pass in one field does not establish support in the others.
Use another tab or document as B where needed.
Use [windows-fields.html](windows-fields.html) directly in each browser.

| Application | Field |
|---|---|
| Settings | Search |
| ChatGPT Desktop | Unsent draft |
| Notepad | Windows 11 document |
| Word desktop | Editable rich document |
| Chrome | Input A/B · textarea · contenteditable · formatted paragraph |
| Edge | Input A/B · textarea · contenteditable · formatted paragraph |
| Firefox | Input A/B · textarea · contenteditable · formatted paragraph |
| Slack (Electron) | Empty self-DM composer, clear without sending |
| VS Code (Electron) | Untitled plain text **editor buffer** |
| VS Code | Find box |
| Each browser | Dummy password and read-only |
| VS Code integrated terminal and Windows Terminal | Prompt, no Enter |
| Word | Protected or read-only document |
| Existing excluded or elevated app, IME composition | If already available |

For negative checks use dummy P O R T and tap, then the automatic prefix. Expect normal app
behavior, no correction or source switch. Never elevate TypeClaw or change security
settings. Record unavailable cases separately. Check a full exclusion and an
automatic-only exclusion separately if configured. Manual should work in the latter.

For the matrix harness, right-click the test tray icon to quit, then return to the first console. It
prints aggregate timing and distinct reasons. Close the HKL console and reopen
the installed agent. For failures, repeat only the failing row in a fresh
diagnostic session (choose N for the Notepad prompts). Report app version, field,
row, starting and ending HKL, text/caret/Undo match yes or no, first relevant
reason and the timing summary. No document contents or keystroke recordings.
Short prefixes can produce `no_correction_plan` during normal typing. Report
`alt_not_verified` for a missed tap even if a slower second attempt succeeds.
