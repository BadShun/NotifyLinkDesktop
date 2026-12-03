# NotifyLink Desktop

![NotifyLink Desktop 应用图标](packaging/io.notifylink.Desktop.png)

NotifyLink Desktop 是用 Rust 编写的桌面接收端，用于接收同一局域网内 NotifyLink Android 应用转发的通知。[NotifyLink Android 应用仓库](https://github.com/BadShun/NotifyLink)

桌面端由运行概览、设备管理、转发规则、隐私和通用设置组成。任务栏托盘可显示连接状态、暂停转发、打开窗口和退出。系统没有托盘宿主时，关闭窗口会退出程序。

## 运行

```bash
cargo run --locked --release
```

手机和电脑接入同一局域网。在手机的「连接设备」页选择附近的电脑，或填写桌面端显示的 IPv4 地址和端口。将桌面端配对码粘贴到手机。桌面端也生成包含同一份连接信息的二维码，当前 Android 版使用手动方式。新配对码在五分钟内可登记一台设备，已登记设备可用保存的凭证重连。移除设备会撤销其凭证。

默认端口为 TCP 8765，局域网发现使用 UDP 8765。Linux 使用 freedesktop 原生通知和 StatusNotifierItem，例如 Mako 与 Waybar。Windows 使用 Toast 和系统托盘，macOS 走系统通知与菜单栏 API。通知使用手机传来的原始标题，并通过应用图标表示来源。是否可见、是否播放声音由系统通知设置决定。

设置、配对身份及 PNG 图标保存在用户目录下的 `.notifylink`。桌面端记录推送计数、设备和应用规则，消息正文只在转发时处理。原有测试接收端生成的证书、配对凭证和图标目录可直接复用。Python 原型仅供测试，运行 Rust 桌面端前可退出占用默认端口的测试进程。

可用 `--bind` 限定监听 IPv4，`--port` 临时指定端口，`--config-dir` 指定独立配置目录。 `--headless` 使用同一套 Rust 接收逻辑，便于协议测试。程序已配对且系统有托盘时，`--background` 启动后留在托盘。

## 打包

### Fedora

```bash
scripts/package-fedora.sh --build-only
```

需要 `rpm-build`、`desktop-file-utils` 和 Rust 工具链，产物位于 `target/fedora/`。加上 `--clean` 可让 rpmbuild 在隔离目录从当前源码编译。省略 `--build-only` 会在构建后通过 DNF 安装。

### Windows x64

```powershell
.\scripts\package-windows.ps1
```

在 Windows 安装 Rust 的 `x86_64-pc-windows-msvc` 目标、Visual Studio Build Tools 的 x64 C++ 工具和 Redistributable 文件，以及 Inno Setup 6。需要手动定位编译器时使用 `-InnoSetupCompiler`。安装器写入 `target\windows\`。

## 协议

与 Android 现有 TCP/TLS JSON 行协议兼容，使用证书指纹和配对凭证验证连接。通知可携带内容寻址的图标标识，接收端只在缓存缺失时请求 PNG。参考设计中的 `app_name`、`content`、`timestamp` 等字段也可识别。

## QQ 群交流

<img src="assets/qq-group.png" alt="NotifyLink QQ 群 1134203623 入群二维码" width="280">

遇到 Bug 或有希望添加的功能，欢迎加入 NotifyLink QQ 群交流。可搜索群号 **1134203623**，也可用 QQ 扫描上方二维码加群。
