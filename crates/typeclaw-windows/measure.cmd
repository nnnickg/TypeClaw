@echo off
setlocal
echo Quit every TypeClaw tray agent. Keep your configured pack and keyboard. See windows-regression.md.
choice /c BC /m "B for verified 1.3.0 baseline, C for candidate"
if errorlevel 3 exit /b 1
if errorlevel 2 (set "APP=typeclaw-windows.exe") else (set "APP=baseline-1.3.0.exe")
if not exist "%~dp0%APP%" exit /b 1
echo Starting %APP%
start "" "%~dp0%APP%"
timeout /t 3 /nobreak >nul
tasklist /fi "imagename eq %APP%" /nh | findstr /i /l "%APP%" >nul
if errorlevel 1 (
    echo Agent failed to start. Quit any other TypeClaw agent.
    pause
    exit /b 1
)
"%~dp0physical-check.exe" --exact editor::physical::physical_latency --ignored --nocapture
echo Keep the summary and quit the tray agent before the other run.
pause
