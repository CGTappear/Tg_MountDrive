#!/usr/bin/env bash
# Linux integration run with real WebDAV and rclone. Only the Windows mount is recorded.
set -eu
cd "$(dirname "$0")"
export TMP_DRIVE=$(mktemp -d)
trap 'if [[ -n ${server:-} ]]; then kill "$server" || true; fi; rm -rf "$TMP_DRIVE"' EXIT
pwsh -NoProfile -Command '$ErrorActionPreference="Stop"; Get-ChildItem *.ps1 | ForEach-Object { [void][scriptblock]::Create((Get-Content $_ -Raw)) }'
mkdir "$TMP_DRIVE/root"
touch "$TMP_DRIVE/root/sample"
mkdir "$TMP_DRIVE/root/我的 Drive" "$TMP_DRIVE/root/TG-Large"
token=$(openssl rand -hex 32)
port=$(python3 -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1",0)); print(s.getsockname()[1])')
export RCLONE_CONFIG_TGLOCAL_URL="http://127.0.0.1:$port/dav/$token/"
cat > "$TMP_DRIVE/client" <<'SH'
#!/bin/sh
echo "$@" >> "$TMP_DRIVE/calls"
if [ "$1" = mount ]; then exit 0; fi
exec rclone "$@"
SH
chmod +x "$TMP_DRIVE/client"
connect() { pwsh -NoProfile -File ./Connect.ps1 -Rclone "$TMP_DRIVE/client" "$@"; }
if RCLONE_CONFIG_TGLOCAL_URL=https://example.org/ connect -Probe 2>/dev/null; then exit 1; fi
test ! -f "$TMP_DRIVE/calls"
connect &
job=$!
sleep 2
rclone serve webdav "$TMP_DRIVE/root" --addr "127.0.0.1:$port" --baseurl "dav/$token" --config /dev/null > "$TMP_DRIVE/server.log" 2>&1 &
server=$!
wait "$job"
test "$(grep -c '^lsf ' "$TMP_DRIVE/calls")" -ge 2
grep '^mount tglocal: T: .*--read-only' "$TMP_DRIVE/calls"
connect -Drive M -Writable
grep '^mount tglocal: M: .*--vfs-cache-mode full --vfs-cache-max-size 20G' "$TMP_DRIVE/calls"
if grep -q "$token" "$TMP_DRIVE/calls"; then exit 1; fi
if RCLONE_CONFIG_TGLOCAL_URL="http://127.0.0.1:$port/dav/$(openssl rand -hex 32)/" connect -Probe 2>/dev/null; then exit 1; fi
connect -MainChannel "我的 Drive" -Writable
grep "^mount tgvolume: T:" "$TMP_DRIVE/calls"
pwsh -NoProfile -File ./roundtrip.ps1
echo PASS
