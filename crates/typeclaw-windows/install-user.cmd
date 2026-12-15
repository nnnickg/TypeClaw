@echo off
setlocal
echo Install TypeClaw for this user and start it at sign-in?
echo Quit any running copy from its tray icon before installing.
choice /c YN /m "Continue"
if errorlevel 2 exit /b 0
set "TYPECLAW_SOURCE=%~dp0typeclaw-windows.exe"
set "TYPECLAW_TEMPLATE=%~dp0config.toml"
powershell.exe -NoProfile -Command ^
  "$ErrorActionPreference = 'Stop';" ^
  "$dir = Join-Path $env:LOCALAPPDATA 'Programs\TypeClaw';" ^
  "$exe = Join-Path $dir 'TypeClaw.exe';" ^
  "New-Item -ItemType Directory -Force -Path $dir | Out-Null;" ^
  "Copy-Item -LiteralPath $env:TYPECLAW_SOURCE -Destination $exe -Force;" ^
  "$configDir = Join-Path $env:USERPROFILE '.config\typeclaw';" ^
  "$config = Join-Path $configDir 'config.toml';" ^
  "if (-not (Test-Path -LiteralPath $config)) {" ^
  "  New-Item -ItemType Directory -Force -Path $configDir | Out-Null;" ^
  "  [IO.File]::Copy($env:TYPECLAW_TEMPLATE, $config, $false);" ^
  "};" ^
  "$link = Join-Path ([Environment]::GetFolderPath('Startup')) 'TypeClaw.lnk';" ^
  "$shortcut = (New-Object -ComObject WScript.Shell).CreateShortcut($link);" ^
  "$shortcut.TargetPath = $exe; $shortcut.WorkingDirectory = $dir; $shortcut.Save();" ^
  "Start-Process -FilePath $exe"
if errorlevel 1 (
    echo Installation failed.
    pause
    exit /b 1
)
