# [![](assets/desktop/banner.svg)](https://github.com/AsabaLazy/leinux)

[![CI](https://github.com/AsabaLazy/leinux/actions/workflows/ci.yml/badge.svg)](https://github.com/AsabaLazy/leinux/actions/workflows/ci.yml)
[![Core Check](https://github.com/AsabaLazy/leinux/actions/workflows/check-core.yml/badge.svg)](https://github.com/AsabaLazy/leinux/actions/workflows/check-core.yml)
[![Version](https://img.shields.io/github/v/tag/AsabaLazy/leinux?label=version)](https://github.com/AsabaLazy/leinux/tags)
[![Arch Repo](https://img.shields.io/badge/Arch_Linux-aslz-1793d1?logo=arch-linux&logoColor=white)](https://github.com/AsabaLazy/aur-ASLZ)
[![License](https://img.shields.io/github/license/AsabaLazy/leinux)](LICENSE)

[English](README.md) | [中文](README_zh-CN.md)

## 🚀 介绍

Leinux 是一款使用 Rust 与 GPUI（`gpui-kit` / `gpui-component`）开发的轻量级、现代化雷神加速器 x86_64 Linux 原生客户端，将 GPUI 原生桌面界面、`lgd` 命令行工具与基于 `cgroup v2` 的策略路由守护进程融合为单一原生二进制（约 38 MB）。

> 当前 `gpui-ui` 分支为实验性 UI 重写：控制面板已从 GTK4/libadwaita 迁移到 GPUI，当前仅启用 Wayland 后端。后台守护进程、CLI 与进程级加速逻辑保持不变。

除常规一键全局海外加速外，Leinux 原生支持接入 Steam 启动选项（`lgd %command%`），将加速流量严格隔离在目标游戏进程树内，并随游戏启动与退出全自动恢复、暂停雷神官网付费时长。

## ✨ 主要特性

- 🪶 **原生 GPU 渲染体验** — 主界面采用 GPUI（`gpui-kit` + `gpui-component`）原生渲染，非 Electron、非 WebView 套壳。
- 🎯 **全局 / 按应用加速** — 可在 GPUI 控制台选择“仅加速所选应用”，维护进程名/可执行文件/命令行关键词列表；列表内的进程树进入 `leinux-games` cgroup 走加速，其它应用直连，也保留全局加速模式。
- 🔄 **应用内重启服务** — 白名单与加速范围和账号/区服配置一起持久化；修改配置后直接通过应用内“重启 Leinux 服务”重置 daemon 与核心服务，无需重启电脑。
- 💾 **单二进制个人安装与自动复用** — 同一个 `leinux` 二进制同时提供 GUI、CLI 与 daemon 功能，不再额外创建 `leinux-gui` 目录或命令。打开界面时会检查 `~/.local/bin/leinux` 与 `~/.local/share/leinux/version.json`：首次使用提供初始化安装界面；已安装时自动比较版本，较新则更新，相同或较新则直接复用，不会降级。安装会创建用户桌面入口和图标，可从任意目录、应用菜单或终端 `leinux` 命令打开，无需 root 权限。
- 🔐 **系统服务标准授权更新** — 当 `/usr/bin/leinux` 落后于界面版本时，可在首选项或应用列表错误提示中点击“系统授权更新”，由 `pkexec` 拉起桌面环境的 Polkit 系统授权窗口，一次性更新系统 daemon 并重启服务；Leinux 自身不收集、不保存也不记录管理员密码。
- 🎮 **Steam 与进程级分流** — 在 Steam 启动项填入 `lgd %command%`（或终端执行 `lgd [-a 区服] <命令...>`），通过内核 `cgroup v2` 仅加速目标进程树（自动涵盖 Proton / Wine 子进程并回收逃逸子进程），对游戏内存零注入、不触发反作弊，日常浏览器与下载直连互不干扰。
- ⏱️ **全自动时长托管** — 启动游戏或开启加速时自动恢复官网时长，退出游戏、手动停止或系统关机（`SIGTERM`）时自动拆毁隧道并暂停时长，杜绝忘关加速白扣时长。
- 🌐 **双引擎一键弹窗登录** — 同时兼容 Chromium 全系与 Firefox 全系浏览器（含 Flatpak 版）小窗登录，无需安装手机雷神 App 即可完成裸机硬件绑定与凭证持久自动续期。
- 🌍 **七大洲云端发现、三轮测速与切节点** — 从雷神云端动态同步七大洲全部可用区服，启动瞬间多线程三轮并发 TCP 握手测速（综合中位延迟、抖动与丢包评分，自动过滤软路由 TProxy 假延迟），并支持一键轮换节点（`--switch-node`）。
- 🛡️ **软路由与局域网无感共存** — `LEIGOD_GUARD` 防火墙保护链自动放行局域网段、软路由 Fake-IP（`198.18.0.0/15`）、非游戏常用域名 DNS 及存量连接。
- 🔒 **严格沙盒与遥测屏蔽** — 基于 `systemd` 只读文件系统沙盒（`ProtectSystem=strict`）运行，默认拦截非必要的日志与遥测上报。

## 🎮 Steam 与命令行使用

在 Steam 游戏属性的**启动选项**中填入以下命令，即可启用单游戏进程专享加速并随游戏退出自动暂停时长：

```bash
lgd %command%
```

如需为特定游戏单独固定区服（如日本 `jp`、中国台湾 `tw`、韩国 `kr`），添加 `-a` 参数即可（支持与 `mangohud` 等工具串联）：

```bash
lgd -a jp %command%
```

| 命令 | 功能说明 |
| --- | --- |
| `lgd` | 自动拉起后台服务并打开原生 GPUI 桌面控制面板。 |
| `leinux --gui` | 检查个人 GUI 安装，必要时初始化/更新后打开控制面板。 |
| `leinux --gui-install` | 将当前二进制安装或更新到 `~/.local/bin/leinux`。 |
| `lgd [-a 区服] <命令...>` | 在独立 `cgroup v2` 隧道内专享加速运行程序，进程树全部退出后自动暂停官网时长。 |
| `lgd --login` | 弹出官方登录小窗口，登录成功后自动完成设备绑定与凭证保存。 |
| `lgd --list` | 按七大洲分类列出云端动态同步的全部可用区服及节点数。 |
| `lgd --start [区服]` | 免开界面恢复时长并启动全局海外加速（不传参数默认沿用上次区服）。 |
| `lgd --switch-node` | 在当前加速区服内轮换到下一个最优节点。 |
| `lgd --pause` | 仅断开加速隧道并暂停官网账号时长（保持后台守护服务运行）。 |
| `lgd --stop` | 暂停官网账号时长并停止后台 `systemd` 服务。 |
| `lgd --status` | 查看服务运行状态、当前隧道模式、节点延迟与账号剩余时长。 |
| `lgd --port <端口>` | 修改本地守护服务端口（写入 `/etc/default/leinux`）并重启服务。 |

## ⬇️ 安装

### Arch Linux（`[aslz]` 软件源）

按 [AsabaLazy/aur-ASLZ](https://github.com/AsabaLazy/aur-ASLZ) 说明在 `/etc/pacman.conf` 中添加 `[aslz]` 源后执行：

```bash
sudo pacman -Sy leinux-bin
```

### 通用 Linux（Debian / Ubuntu / Fedora / Arch / openSUSE）

```bash
git clone https://github.com/AsabaLazy/leinux.git
cd leinux
sudo ./install.sh
```

### GPUI 个人界面安装

在 Wayland 会话中直接运行已构建或下载的 `leinux`（或 `leinux --gui`），首次打开会进入初始化安装界面，将个人安装放到 `~/.local/bin/leinux`。也可以非交互执行：

```bash
./leinux --gui-install
```

安装后直接在终端运行 `leinux` 即可，桌面入口为
`~/.local/share/applications/io.github.asabalazy.leinux.desktop`，版本清单在 `~/.local/share/leinux/version.json`。从旧目录或其他位置再次打开 Leinux 时，会优先复用已安装版本，并在当前二进制版本更新时自动更新；后台加速服务仍由 `/usr/bin/leinux` 提供。

## 📄 许可证与声明

本仓库原创代码采用 [MIT License](LICENSE) 开源。雷神闭源运行组件（`acc-gw.router.amd64`）与 IP 库（`ipdatacloud_country.xdb`）在安装或构建时从雷神官方服务器下载并校验 SHA-256，其权利归各自所有者所有，详见 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)。
