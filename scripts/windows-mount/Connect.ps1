# Run in a dedicated PowerShell process. Never put the private URL in argv.
param(
    [Parameter(Mandatory)][string]$Rclone,
    [ValidatePattern('^[D-Z]$')][string]$Drive = 'T',
    [switch]$Probe,
    [string]$MainChannel,
    [switch]$Writable
)
$ErrorActionPreference = 'Stop'
if ($env:OS -eq 'Windows_NT') {
    # rclone emits UTF-8 folder names even on legacy Windows console code pages.
    [Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
}
$mount = "${Drive}:"
if (!$Probe -and (Get-PSDrive -Name $Drive -ErrorAction SilentlyContinue)) {
    throw 'Drive letter busy'
}
$url = $env:RCLONE_CONFIG_TGLOCAL_URL
if ($url -cnotmatch '\Ahttp://127\.0\.0\.1:([1-9][0-9]{3,4})/dav/[0-9a-f]{64}/\z' -or
    [int]$Matches[1] -lt 1024 -or [int]$Matches[1] -gt 65535) {
    throw 'Invalid local WebDAV link'
}
$env:RCLONE_CONFIG_TGLOCAL_TYPE = 'webdav'
$env:RCLONE_CONFIG_TGLOCAL_VENDOR = 'other'
$env:NO_PROXY = '127.0.0.1,localhost'
$remote = 'tglocal:'
if ($MainChannel) {
    if ($MainChannel -notmatch '\A[\p{L}0-9 _-]{1,100}\z' -or $MainChannel.Trim() -ne $MainChannel -or $MainChannel -eq 'TG-Large') {
        throw 'Invalid main channel'
    }
    $env:RCLONE_CONFIG_TGPARTS_TYPE = 'chunker'
    $env:RCLONE_CONFIG_TGPARTS_REMOTE = 'tglocal:TG-Large'
    $env:RCLONE_CONFIG_TGPARTS_CHUNK_SIZE = '1500Mi'
    $env:RCLONE_CONFIG_TGVOLUME_TYPE = 'combine'
    $env:RCLONE_CONFIG_TGVOLUME_UPSTREAMS = '"Main=tglocal:' + $MainChannel + '" Large=tgparts:'
    $remote = 'tgvolume:'
}
$nullConfig = if ($env:OS -eq 'Windows_NT') { 'NUL' } else { '/dev/null' }
$flags = @('--config', $nullConfig, '--log-level', 'EMERGENCY', '--contimeout', '4s', '--retries', '1', '--low-level-retries', '1')
for ($attempt = 0; $attempt -lt 60; $attempt++) {
    $folders = @(& $Rclone lsf tglocal: --dirs-only @flags 2>$null)
    if ($LASTEXITCODE -eq 0) {
        if (!$MainChannel) { break }
        if ($folders -ccontains "$MainChannel/" -and $folders -ccontains 'TG-Large/') {
            & $Rclone lsf tgvolume:Large @flags *> $null
            if ($LASTEXITCODE -eq 0) { break }
        }
    }
    if ($Probe -or $attempt -eq 59) { throw 'WebDAV unavailable' }
    Start-Sleep -Seconds 5
}
if ($Probe) { return }
if (Get-PSDrive -Name $Drive -ErrorAction SilentlyContinue) { throw 'Drive letter busy' }
if ($Writable) {
    # Allow a slow Telegram upload to finish after the local PUT body is sent.
    $flags += @('--timeout', '1h', '--vfs-cache-mode', 'full', '--vfs-cache-max-size', '20G')
} else {
    $flags += '--read-only'
}
& $Rclone mount $remote $mount --volname TelegramDrive @flags *> $null
if ($LASTEXITCODE -ne 0) { throw 'Mount failed' }
