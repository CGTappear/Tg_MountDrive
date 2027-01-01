@echo off
powershell.exe -NoProfile -ExecutionPolicy RemoteSigned -File "%~dp0AutoMount.ps1" -Action Verify
pause
