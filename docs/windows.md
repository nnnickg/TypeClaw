# TypeClaw for Windows 11 x64

The portable executable is unsigned. Test in a scratch document first.
See the [physical keyboard checks](windows-acceptance.md) for editor coverage.

## Run

1. Enable an English keyboard and a keyboard for the secondary pack (Ukrainian
   by default). The worker refreshes the enabled list during input. It remembers
   the exact source per control. See the [layout rules and keyboard checks](layouts.md)
   for equivalent profiles, UK, Canada, and safe fallback.
2. Quit any previous build. Extract the zip and start `typeclaw-windows.exe`
   as a regular user. Look for the TypeClaw icon in the notification area,
   including the hidden icons list. There is no main window or console.
3. Try a native Windows Edit or RichEdit field, such as a blank Notepad document.
   With your secondary layout active, press the physical H E L L O keys and pause. Check for
   `hello` and an English layout on the next key. A correction can happen before
   you finish the word.
4. Tap **Left Alt** by itself. Try typing `ab` in English and tapping Left Alt
   twice, pausing after each tap. Expect the secondary rendering of `ab`,
   then `ab` in English. After whitespace the tap only changes the layout.
   Check that no menu opens and that Alt+Tab, Alt+F, Shift+Alt, Alt+click and
   Right Alt / AltGr still behave normally.
5. Right-click the TypeClaw tray icon to quit. A second launch in the same
   session exits without installing another pair of hooks.

## Optional per-user installation

Portable runs leave sign-in settings alone. To start TypeClaw at sign-in,
quit the portable agent, run `install-user.cmd` from the extracted zip and
confirm the prompt. It copies the executable to
`%LOCALAPPDATA%\Programs\TypeClaw\TypeClaw.exe`, creates a TypeClaw shortcut
in your Startup folder and starts the agent. No administrator rights needed.

To stop automatic launch, open `shell:startup` with Win+R and delete
`TypeClaw.lnk`. To uninstall, also quit the agent and remove the installed
executable. Your personal configuration and language packs are separate.

## Limits and privacy

- The hook queues physical positions and deletion events. A worker checks the
  focused window, executable policy, privilege level, UI Automation element,
  password status, composition, editability and caret. Left Alt down and up
  share a request generation. Only a recent field check enables menu suppression.
  The worker independently validates the field and caret before editing. Chords and injected input never request a correction.
- The worker samples up to the token limit plus a boundary on each side and room for a pending delimiter.
  Manual correction after deletion uses the entire current word, including
  any suffix following the caret. All possible positions for a character must
  agree when physical history is incomplete. Automatic correction needs the
  entire matching stroke sequence. A lone comma needs a tap.
- Native controls use one undoable EM_REPLACESEL. Word document panes use
  [Office's window object](https://learn.microsoft.com/en-us/windows/win32/api/oleacc/nf-oleacc-accessibleobjectfromwindow)
  and [Range.Text](https://learn.microsoft.com/en-us/office/vba/api/word.range.text).
  For other editors, TypeClaw checks for
  [IAccessibleEditableText](https://accessibility.linuxfoundation.org/a11yspecs/ia2/docs/html/interface_i_accessible_editable_text.html)
  on the focused element when a word is part of a longer field. The provider
  must report the same caret context as UI Automation. TypeClaw calls
  `replaceText` once and checks the replacement and surrounding text.
  For eligible text boxes without an editable range, TypeClaw can select the
  verified word, enter its replacement and restore the caret in one keyboard
  batch. It also uses this approach for simple single words in plain fields.
  Custom key handling or a focus change during delivery can interrupt an edit.
  Set the environment variable `TYPECLAW_RANGE_BATCH=0` before launching
  TypeClaw to disable this method.
  A plain textbox can also use a single
  [UI Automation value update](https://learn.microsoft.com/en-us/windows/win32/api/uiautomationclient/nf-uiautomationclient-iuiautomationvaluepattern-setvalue)
  when its entire document and value match the target word. Without a safe
  operation TypeClaw skips the field. The editor controls Undo grouping.
- Windows schedules corrections after 15 ms, or 80 ms for automatic
  correction when keys arrive less than 60 ms apart. A plain Space can
  complete a queued word after 2 ms. Other input interrupts the wait.
  UI Automation runs on the worker. If a text provider starts late, the worker can recheck the same focused element. After selection,
  insertion or caret restoration, it can repeat a read only while the exact
  previous state remains visible. A focus change or unexpected range cancels
  the remaining steps. Only verified text and caret restoration allow a
  layout request. The agent confirms the thread HKL separately. A colliding
  key can wait up to 32 ms, or 150 ms for a keyboard batch or provider write.
  A stalled provider may still complete late. The agent never retries a write.
  See the [Windows regression check](windows-regression.md).
- Test in scratch documents only. See the [physical results and checklist](windows-acceptance.md)
  for unverified fields and expected exclusions.

## Configuration

The installer copies the bundled `config.toml` to
`%USERPROFILE%\.config\typeclaw\config.toml` if it is missing. Existing settings
are preserved. For a portable run, copy the file there yourself or set
`TYPECLAW_CONFIG` to its full path. The agent does not automatically read a file
beside the executable. Quit and restart after edits.

The default pair is English and Ukrainian. Left Alt is fixed. The pack
directory is `%USERPROFILE%\.local\share\typeclaw\packs`. The usual
`TYPECLAW_CONFIG`, `TYPECLAW_PACK_DIR` and `TYPECLAW_DATA_DIR` overrides apply.
Use lowercase executable names in the shared app exclusion lists.

```toml
[apps]
disable_bundle_ids = ["example.exe"]
disable_auto_bundle_ids = ["notepad.exe"]
```

## Opt-in diagnostics

For a field-specific report use `check-editors.cmd` in the Windows test build.
See [stage reports](windows-regression.md#reading-a-stage-report).

Quit the tray agent first. In PowerShell, start a fresh session with a new file.

```powershell
$env:TYPECLAW_DIAGNOSTICS = Join-Path $env:TEMP ("TypeClaw-" + [guid]::NewGuid() + ".log")
Start-Process .\typeclaw-windows.exe
$log = $env:TYPECLAW_DIAGNOSTICS
Remove-Item Env:TYPECLAW_DIAGNOSTICS
Get-Content $log -Wait
```

Diagnostics are off by default. A nonempty value names a file that must not
already exist. A background writer records each distinct reason, HKL and error
combination once per run. It records no text, keys, timestamps, event counts,
window titles or application names. The queue can drop messages under load.
Quit the tray agent to stop logging. Start normally for a non-diagnostic run.

| Reason | Meaning |
| --- | --- |
| `unsupported_active_hkl` | The active thread layout matched neither supported map. |
| `focus_changed` | Focus changed or was unavailable. |
| `stale_request` | New input, an expired request, a changed layout or caret, or a full queue prevented the edit. |
| `protected_or_read_only` | Password, read-only, protected or elevated context, or safety state unavailable. |
| `excluded_surface` | App exclusion or terminal. |
| `ime_or_composition` | IME or active or unverifiable composition. |
| `unverified_text_range` | Missing writable range, unreliable caret, selection or oversized token. |
| `alt_not_verified` | No recent field check for menu suppression at Alt release. |
| `selection_timeout` | A selection or committed edit outlasted the collision wait. |
| `editor_rejected` | The control, app policy or UI Automation safety checks blocked processing. |
| `no_correction_plan` | The engine declined the token. This is expected for many short prefixes. |
| `edit_failed` | An edit message or verification failed. |
| `layout_request_failed` | The request failed or the target HKL was not observed within 250 ms. |
| `alt_release_failed` | Windows did not accept the complete menu-suppression batch. |

## Timing

Set `TYPECLAW_TIMINGS` to a fresh file path before launching. Right-click the
tray icon to flush aggregate counts, conservative p50 and p95 bounds and maxima in
microseconds. Hook time covers TypeClaw handling through the interception
decision, excluding other hooks. The target is p95 below 1,000 µs.
Replacement time ends at verified text and caret restoration.
Confirmed time runs from the triggering key down or Alt release through queue
delay, readback, caret restoration and the observed HKL. Empty toggles are
excluded. Failed attempts are also included in rejected or stale requests.
Overflows count hook samples at least 1 ms, replacement samples at least 100 ms or other worker samples at least 1 s.
Queue drops are separate. No per-event timing is stored.

## Physical Notepad check

Enable multiple English keyboards and one keyboard matching your secondary
pack. Start the diagnostic agent. In a second PowerShell window at the
repository root, choose an automatic test word for your pack as described in
[the checklist](windows-acceptance.md), then run the observer.

```powershell
cargo test --locked -p typeclaw-windows notepad_physical -- --ignored --nocapture
```

Keep the console visible beside the new scratch Notepad tab. The observer
checks the focused Notepad control and its thread HKL. It never sets a layout,
injects typing or invokes the correction path.

Start with `port`, Backspace and a standalone Left Alt. Expect the secondary
layout’s rendering of `por`. Tap again to restore `por` and the starting source.
Follow [the full checklist](windows-acceptance.md) for the remaining rows.

## Build and check

From the repository root on Windows x64 with stable Rust and MSVC build tools:

```powershell
cargo test --locked -p typeclaw-windows
cargo clippy --locked -p typeclaw-windows --all-targets -- -D warnings
cargo build --release --locked -p typeclaw-windows
.\target\release\typeclaw-windows.exe
```

Before wider use, test automatic switching in both directions, manual conversion,
an empty toggle, undo, rapid typing and a focus change during the delay. Verify
no edits in a password field with dummy data, a terminal, an excluded app,
read-only text, a selection and an unrelated layout. Check that exiting restores
normal Alt behavior and stops corrections.
