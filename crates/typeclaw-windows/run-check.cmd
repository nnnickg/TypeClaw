@echo off
setlocal
echo TypeClaw Windows 11 physical checks - disposable documents only.
echo Quit the installed tray agent. Keep your configured secondary pack and keyboard.
echo See windows-acceptance.md in this folder for all steps and expected results.
choice /c YN /m "Start the portable test agent"
if errorlevel 2 exit /b 0
set "BASE=%TEMP%\TypeClaw-%RANDOM%-%RANDOM%-%RANDOM%"
set "TYPECLAW_DIAGNOSTICS=%BASE%.log"
set "TYPECLAW_TIMINGS=%BASE%.timing"
if exist "%TYPECLAW_DIAGNOSTICS%" exit /b 1
if exist "%TYPECLAW_TIMINGS%" exit /b 1
start "" "%~dp0typeclaw-windows.exe"
timeout /t 3 /nobreak >nul
if not exist "%TYPECLAW_TIMINGS%" (
    echo Test agent startup failed. Check for an existing tray agent.
    pause
    exit /b 1
)
echo Diagnostic codes in "%TYPECLAW_DIAGNOSTICS%"
echo Aggregate timing in "%TYPECLAW_TIMINGS%"
start "Foreground HKL" "%~dp0physical-check.exe" --ignored --exact editor::physical::foreground_layout --nocapture
choice /c YN /m "Run the Notepad prompts"
if errorlevel 2 goto matrix
"%~dp0physical-check.exe" --ignored --exact editor::physical::notepad_physical --nocapture
:matrix
echo Follow windows-acceptance.md in the remaining fields.
echo Right-click the test agent tray icon to quit before continuing here.
pause
echo First distinct reasons
type "%TYPECLAW_DIAGNOSTICS%"
echo Aggregate timing
type "%TYPECLAW_TIMINGS%"
echo Close the HKL window. Restart the installed agent when finished.
pause
