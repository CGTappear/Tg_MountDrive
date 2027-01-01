$ErrorActionPreference = 'Stop'
& ./Connect.ps1 -Rclone (Get-Command rclone).Source -MainChannel '我的 Drive' -Probe
$dir = $env:TMP_DRIVE
$size = if ($env:FULL_SIZE) { 15GB } else { 15MB }
if (!$env:FULL_SIZE) { $env:RCLONE_CONFIG_TGPARTS_CHUNK_SIZE = '1500Ki' }
$file = [IO.File]::Create("$dir/input")
$file.SetLength($size)
for ($i=0; $i -lt 11; $i++) {
    $file.Position = [long]($i * ($size / 11))
    $file.WriteByte($i + 1)
}
$file.Close()
function Invoke-Transfer {
    & rclone @args --config /dev/null --retries 1 --low-level-retries 1 --log-level EMERGENCY
    if ($LASTEXITCODE) { throw 'rclone failed' }
}
Invoke-Transfer copyto "$dir/input" tgvolume:Large/test.bin
$pieces = @(Get-ChildItem "$dir/root/TG-Large")
if ($pieces.Count -ne 12 -or ($pieces | Where-Object Length -gt 1500MB)) { throw 'Unexpected parts' }
if (Get-ChildItem "$dir/root/我的 Drive") { throw 'Main polluted' }
if ((Invoke-Transfer lsf tgvolume:Large) -join ',' -ne 'test.bin') { throw 'Unexpected listing' }
Invoke-Transfer copyto tgvolume:Large/test.bin "$dir/output"
if ((Get-FileHash "$dir/input").Hash -ne (Get-FileHash "$dir/output").Hash) { throw 'Mismatch' }
Write-Host "$size bytes, 11 parts plus metadata, clean Main, SHA256 matched"
