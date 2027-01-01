@echo off
setlocal
set "TG_MOUNT_DIR=%~dp0"
echo Open Telegram Drive and enable WebDAV with file changes first.
echo Use two separate private channels. The large-file channel must be named TG-Large.
echo This will enable write access and start the mount at Windows login.
powershell.exe -NoProfile -ExecutionPolicy RemoteSigned -Command "$name=Read-Host 'Main channel name as shown in WebDAV'; if ([string]::IsNullOrWhiteSpace($name)) {throw 'Main channel required'}; & (Join-Path $env:TG_MOUNT_DIR 'AutoMount.ps1') -MainChannel $name -Writable"
pause
