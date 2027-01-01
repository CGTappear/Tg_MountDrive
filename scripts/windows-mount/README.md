# Windows 登录自动挂载

适合单个 Telegram 账号。Windows 登录后启动 Telegram Drive，等待本机 WebDAV 就绪，默认挂载为 T 盘。需要正常登录的桌面客户端。不要以管理员身份运行。

1. 安装 [WinFsp](https://winfsp.dev/) 。如果脚本目录已有 rclone.exe，无需另行安装。否则安装 [rclone](https://rclone.org/downloads/)，在新终端确认 `rclone version` 可用。使用支持 combine 和 chunker 的新版 rclone。
2. 在 Telegram Drive 中准备两个不同的私密频道。主频道可沿用已有名称，另建空频道 `TG-Large`，确认二者在 WebDAV 根目录可见且名称唯一。主频道名支持中文、字母、数字、空格、下划线和短横线。
3. 设置 → WebDAV，生成并复制私人链接，开启服务和允许文件修改。持有链接的本机程序也能修改文件，请保密。不要把链接发到聊天中。
4. 解压后审阅脚本。如果 Windows 标记了下载来源，请确认可信后在压缩包属性中解除锁定并重新解压。双击 Install.cmd，按提示输入主频道名和链接。链接用当前用户的 Windows DPAPI 加密，启动项位于当前用户的启动文件夹。默认启用写入。脚本找不到程序或 T 盘被占用时，在解压目录打开 PowerShell，按实际路径和盘符调整以下命令。省略 -Writable 可只读挂载。

```powershell
powershell.exe -NoProfile -ExecutionPolicy RemoteSigned -File .\AutoMount.ps1 -AppPath "D:\Telegram Drive\app.exe" -Drive M -MainChannel "我的网盘" -Writable
```

- **Main** 直接对应主频道，只放普通小文件。**Large** 对应 TG-Large，单文件超过 1500 MiB 后自动拆分，读取时组合。将大文件直接拖入 Large 根目录。不要在 Main 上传超限文件，两个目录间不会自动分流。不要创建子目录或直接编辑后台频道中的分片和清单。Telegram 客户端仍可在 TG-Large 中看到它们。此格式不兼容 TDMP1，没有附加加密。
- 本地 VFS 缓存目标为 20 GiB，可能临时超出。预留上传缓存及 WebDAV 暂存空间。复制结束后后台仍可能上传，确认上传完成再退出。禁止挂载期间切换账号。缓存可含明文，卸载不会清理缓存。保留原始备份。
- 首次安装检查盘符、卷标和目录读取。注销再登录，双击 Verify.cmd 复查两个目录是否可读取。用非敏感测试文件先试小文件，再试超过 1500 MiB 的文件。等后台传输完成后，在全新缓存环境回读，用 Get-FileHash 比较源文件和下载文件，检查主频道未出现分片。
- Remove 删除登录快捷方式和加密链接。确认写入完成后注销可停止当前挂载。更换链接或路径时先移除、注销，然后重新安装。状态在 %LOCALAPPDATA%\TelegramDriveMount\status.txt。
- Install.cmd 优先使用上一级目录的 TelegramDrive.exe，随后检查默认安装位置。请勿移动已配置的程序。自定义命令省略 -MainChannel 时直接挂载原始 WebDAV 根目录，不会启用分片。

```powershell
powershell.exe -NoProfile -ExecutionPolicy RemoteSigned -File .\AutoMount.ps1 -Action Verify
powershell.exe -NoProfile -ExecutionPolicy RemoteSigned -File .\AutoMount.ps1 -Action Remove
```

Linux 集成测试需要 PowerShell 7、rclone、Python 3 和 OpenSSL。运行 bash e2e.sh，或 FULL_SIZE=1 bash e2e.sh 测试 15 GiB（至少预留 35 GiB）。使用本地 WebDAV 和真实 rclone，仅记录 mount 命令，不加载 Windows 驱动，不访问 Telegram。
