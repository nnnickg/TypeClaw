# TypeClaw for Windows 11 x64

Experimental native tray agent. The portable executable is unsigned. Test in a
scratch document first. Desktop behavior still needs verification on Windows 11.

## Run

1. Install the US English and Ukrainian keyboards in Windows. Restart TypeClaw
   after changing installed layouts. Other languages require a matching local pack.
2. Quit any previous build. Extract the zip and start `typeclaw-windows.exe`
   as a regular user. Look for the TypeClaw icon in the notification area,
   including the hidden icons list. There is no main window or console.
3. Try a native Windows Edit or RichEdit field, such as a blank Notepad document.
   With Ukrainian active, type `руддщ` and pause before pressing space. Check for
   `hello` and an English layout on the next key. A correction can happen before
   you finish the word.
4. Tap **Left Alt** by itself. Try typing `ab` in English and tapping Left Alt
   twice, pausing after each tap. Expect `фи` and then `ab` on a standard
   Ukrainian keyboard. After whitespace the tap only requests a layout change.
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

- A standalone Left Alt release in a native editable control sends an
  unassigned key and Alt release to prevent menu activation. This happens
  before the asynchronous checks, so a tap may suppress the menu even if the
  field or app is later skipped. Other Alt combinations pass through.
- The agent observes keyboard and mouse events locally. It filters native
  control classes and styles before queuing work. It checks the password
  character and UI Automation password flag before reading text.
- UI Automation reads up to the configured maximum token length plus one
  character before the caret and checks the next character for a boundary.
  This can include existing text. No clipboard, text logs or network calls.
- Only Unicode Edit, RichEdit20W, RichEdit50W, RichEditD2D and RichEditD2DPT
  controls with a usable UI Automation text selection are eligible. Browsers,
  Electron editors, terminals, password fields, read-only controls, selections
  and unsupported layouts are outside the supported scope.
- The agent waits 35 ms for the original key. Further typing, clicks, changes
  of focus or a stale request can cancel the correction. It only scores the
  whitespace-delimited token at the caret. Backspace cancels pending work.
- TypeClaw selects the token in the focused control and replaces it in one
  undoable edit. It checks the text before requesting a layout change. An app
  can still reject the request or receive new input before the change takes
  effect. The next observation reads the actual foreground thread layout.
  Elevated apps are unsupported.
- A comma can be a letter inside a word when the secondary dictionary
  supports that prefix. A lone comma is below the default automatic switch
  threshold. Tap Left Alt for an explicit conversion.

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
