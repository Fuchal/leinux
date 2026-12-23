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
- 💾 **系统统一安装与启动版本判定** — 唯一安装位置是 `/usr/bin/leinux`，同一个二进制同时提供 GUI、CLI 与 daemon 功能，不再创建个人副本。直接打开系统版本会直接进入主界面；从其他目录或新版二进制启动时会与系统版本比较：当前版本更新时显示更新提示，用户点击“系统授权更新并启动”后才通过 `pkexec` 标准 Polkit 授权更新系统并重启服务；版本相同或系统更新时，显示简短 loading 动画并自动关闭当前窗口、拉起 `/usr/bin/leinux`。
- 🔐 **标准系统授权与无凭据处理** — 系统更新只调用桌面 Polkit 授权窗口；Leinux 自身不收集、不保存也不记录管理员密码，也不在首选项中放置手动更新入口。
- 🧩 **首选项安装运行时环境** — 在“首选项 → 运行时环境”点击“系统授权安装”，通过 Polkit 授权安装系统运行库、`/opt/leigod` 雷神核心组件、systemd 服务、Polkit 规则和桌面入口。安装使用随二进制嵌入的 `install.sh` 与固定 SHA-256 校验值，不会检测或自动追新上游核心。
- 🔎 **启动时检查运行时** — 主界面启动时显示 loading 并检查 `/opt/leigod`、systemd 服务、内嵌运行时版本和固定 SHA-256；缺失或发现可更新版本时弹出下载/更新确认，用户点击后才调用 Polkit 安装，也可以选择“跳过更新”进入主界面。
- 🏷️ **统一窗口与跳过更新** — 启动 loading、系统版本提示、运行时确认和主界面都共用同一个窗口与顶部栏，只切换内容区域；左上角显示 `Leinux vX.Y.Z`（版本号与 Leinux 底部对齐）；更新提示提供“跳过更新”，点击后直接启动系统当前已安装的版本。
- 🧹 **运行时依赖可卸载** — 在“首选项 → 运行时环境”确认后，可通过 Polkit 卸载 `/opt/leigod`、systemd 服务、Polkit 规则和 `/etc/default/leinux`，同时保留应用可执行文件、桌面入口和 `/var/lib/leigod` 用户配置。需要彻底移除应用时，先卸载运行时依赖，再删除 `/usr/bin/leinux`（可选删除 `/usr/bin/lgd`、桌面入口和图标）。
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
| `leinux --gui` | 检查系统安装与版本；必要时授权更新并切换到系统版本。 |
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

### GPUI 启动与系统版本切换

系统安装位置固定为 `/usr/bin/leinux`。如果你直接运行仓库构建、下载包或其他目录中的 `leinux`，界面会先读取系统版本：

- 当前程序版本更高：显示更新提示；用户点击“系统授权更新并启动”后，才拉起系统 Polkit 授权窗口，更新 `/usr/bin/leinux` 并重启 `leinux.service` / `leinux-core.service`，完成后切换到系统版本。
- 版本相同：显示简短 loading 动画与系统已安装提示，然后关闭当前窗口并自动打开 `/usr/bin/leinux`。
- 系统版本更高：提示将使用系统版本，关闭当前窗口并自动打开 `/usr/bin/leinux`。
- 系统尚未安装：提示先运行项目中的 `install.sh` 完成系统安装。

## 📄 许可证与声明

本仓库原创代码采用 [MIT License](LICENSE) 开源。雷神闭源运行组件（`acc-gw.router.amd64`）与 IP 库（`ipdatacloud_country.xdb`）在安装或构建时从雷神官方服务器下载并校验 SHA-256，其权利归各自所有者所有，详见 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)。
