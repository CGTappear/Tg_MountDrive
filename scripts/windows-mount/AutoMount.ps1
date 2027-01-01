param(
    [ValidateSet('Install','Run','Verify','Remove')][string]$Action = 'Install',
    [ValidatePattern('^[D-Z]$')][string]$Drive = 'T',
    [string]$AppPath,
    [string]$MainChannel,
    [switch]$Writable
)
$ErrorActionPreference = 'Stop'
if ($env:OS -ne 'Windows_NT') { throw 'Requires Windows' }
$homeDir = Join-Path $env:LOCALAPPDATA 'TelegramDriveMount'
$config = Join-Path $homeDir 'mount.json'
$link = Join-Path ([Environment]::GetFolderPath('Startup')) 'TelegramDriveMount.lnk'
$log = Join-Path $homeDir 'status.txt'
$worker = Join-Path $homeDir 'Connect.ps1'
if ($Action -eq 'Remove') {
    foreach ($file in @($link, $config)) {
        if (Test-Path -LiteralPath $file) { Remove-Item -LiteralPath $file }
    }
    Write-Host 'Login startup removed. Sign out to end any active mount after uploads finish.'
    return
}
if ($Action -eq 'Install') {
    if (!$AppPath) {
        $AppPath = @("$PSScriptRoot\..\TelegramDrive.exe", "$env:LOCALAPPDATA\Telegram Drive\app.exe", "$env:ProgramFiles\Telegram Drive\app.exe") |
            Where-Object { Test-Path -LiteralPath $_ } | Select-Object -First 1
    }
    if (!$AppPath -or !(Test-Path -LiteralPath $AppPath -PathType Leaf)) { throw 'Supply -AppPath with the installed Telegram Drive executable.' }
    if (!(Get-Service WinFsp.Launcher -ErrorAction SilentlyContinue)) { throw 'Install WinFsp first.' }
    if (Get-PSDrive -Name $Drive -ErrorAction SilentlyContinue) { throw 'Drive letter busy. Choose another with -Drive.' }
    $exe = Join-Path $PSScriptRoot 'rclone.exe'
    if (!(Test-Path -LiteralPath $exe -PathType Leaf)) {
        $exe = (Get-Command rclone.exe -CommandType Application | Select-Object -First 1).Source
    }
    $secret = Read-Host 'Paste the local WebDAV link' -AsSecureString
    $settings = @{
        CacheId = [guid]::NewGuid().ToString()
        MainChannel = $MainChannel
        App = (Get-Item -LiteralPath $AppPath).FullName
        Rclone = $exe
        Drive = $Drive.ToUpperInvariant()
        Writable = [bool]$Writable
        ProtectedUrl = ConvertFrom-SecureString $secret
    }
    try {
        $env:RCLONE_CONFIG_TGLOCAL_URL = [Net.NetworkCredential]::new('', $secret).Password
        & "$PSScriptRoot\Connect.ps1" -Rclone $exe -MainChannel $MainChannel -Probe
    } finally { Remove-Item Env:RCLONE_CONFIG_TGLOCAL_URL -ErrorAction SilentlyContinue }
    New-Item -ItemType Directory -Force -Path $homeDir | Out-Null
    Copy-Item -LiteralPath $PSCommandPath, "$PSScriptRoot\Connect.ps1" -Destination $homeDir -Force
    $settings | ConvertTo-Json | Set-Content -LiteralPath $config -Encoding UTF8
    $shortcut = (New-Object -ComObject WScript.Shell).CreateShortcut($link)
    $shortcut.TargetPath = "$PSHOME\powershell.exe"
    if ($PSVersionTable.PSEdition -eq 'Core') { $shortcut.TargetPath = "$PSHOME\pwsh.exe" }
    $shortcut.Arguments = "-NoProfile -ExecutionPolicy RemoteSigned -NonInteractive -WindowStyle Hidden -File `"$homeDir\AutoMount.ps1`" -Action Run"
    $shortcut.WorkingDirectory = $homeDir
    $shortcut.Save()
    Start-Process -FilePath $link
    $Action = 'Verify'
}
$s = Get-Content -Raw -LiteralPath $config -Encoding UTF8 | ConvertFrom-Json
if ($Action -eq 'Verify') {
    if (!(Test-Path -LiteralPath $link)) { throw 'Login shortcut missing' }
    $root = "$($s.Drive):\"
    for ($i = 0; $i -lt 45; $i++) {
        if ([IO.DriveInfo]::GetDrives() | Where-Object { $_.Name -eq $root -and $_.IsReady -and $_.VolumeLabel -eq 'TelegramDrive' }) {
            $names = @(Get-ChildItem -LiteralPath $root -Name)
            if ($s.MainChannel) {
                foreach ($folder in @('Main', 'Large')) {
                    if ($names -cnotcontains $folder) { throw "Missing mounted folder: $folder" }
                    Get-ChildItem -LiteralPath (Join-Path $root $folder) | Select-Object -First 1 | Out-Null
                }
            }
            Write-Host "Login shortcut present. $root is readable."
            return
        }
        Start-Sleep 2
    }
    throw "Drive not verified. Check $log and Telegram Drive WebDAV settings."
}
try {
    'Starting Telegram Drive' | Set-Content -LiteralPath $log
    if (!(Get-Process -Name ([IO.Path]::GetFileNameWithoutExtension($s.App)) -ErrorAction SilentlyContinue | Where-Object Path -eq $s.App)) {
        Start-Process -FilePath $s.App
    }
    $secret = ConvertTo-SecureString $s.ProtectedUrl
    $env:RCLONE_CONFIG_TGLOCAL_URL = [Net.NetworkCredential]::new('', $secret).Password
    'Waiting for WebDAV or serving drive' | Set-Content -LiteralPath $log
    $env:RCLONE_CACHE_DIR = Join-Path $homeDir $s.CacheId
    & $worker -Rclone $s.Rclone -Drive $s.Drive -MainChannel $s.MainChannel -Writable:$s.Writable
    'Mount ended' | Set-Content -LiteralPath $log
} catch {
    'Mount failed. Check drive letter, app login, link, rclone and WinFsp.' | Set-Content -LiteralPath $log
    exit 1
} finally { Remove-Item Env:RCLONE_CONFIG_TGLOCAL_URL -ErrorAction SilentlyContinue }
