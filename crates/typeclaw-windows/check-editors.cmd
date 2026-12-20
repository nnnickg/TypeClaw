@echo off
setlocal
cd /d "%~dp0"
if not exist typeclaw-windows.exe exit /b 1
echo Quit any previous TypeClaw tray agent. Use empty scratch fields only.
echo Each run checks one field. Start in English and use physical keys.
echo 1 Settings search   2 ChatGPT draft   3 Notepad
echo 4 Chrome input      5 Chrome textarea 6 Chrome editable paragraph
choice /c 123456 /m "Choose a test label"
if errorlevel 7 exit /b 1
if not errorlevel 1 exit /b 1
set "TEST=%ERRORLEVEL%"
set "BASE=%TEMP%\TypeClaw-field-%TEST%-%RANDOM%-%RANDOM%"
set "TYPECLAW_STAGE_LOG=%BASE%.stages.txt"
set "TYPECLAW_DIAGNOSTICS=%BASE%.reasons.txt"
echo Test the automatic word first. Pause for two seconds.
echo Clear the field, select English, type port and tap Left Alt three times, waiting after each.
echo Check the remaining cases in windows-regression.md. Never send a draft.
echo Right-click the TypeClaw tray icon when done. This window will show the results.
start "" /wait "%~dp0typeclaw-windows.exe"
if not exist "%TYPECLAW_STAGE_LOG%" (
    echo No diagnostic session. Check that the previous agent has quit.
    pause
    exit /b 1
)
echo Test label %TEST%. Local stage report in "%TYPECLAW_STAGE_LOG%"
type "%TYPECLAW_STAGE_LOG%"
echo Additional hook and worker codes, once per session
if exist "%TYPECLAW_DIAGNOSTICS%" type "%TYPECLAW_DIAGNOSTICS%"
pause
