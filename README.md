# [![](assets/desktop/banner.svg)](https://github.com/AsabaLazy/leinux)

[![CI](https://github.com/AsabaLazy/leinux/actions/workflows/ci.yml/badge.svg)](https://github.com/AsabaLazy/leinux/actions/workflows/ci.yml)
[![Core Check](https://github.com/AsabaLazy/leinux/actions/workflows/check-core.yml/badge.svg)](https://github.com/AsabaLazy/leinux/actions/workflows/check-core.yml)
[![Version](https://img.shields.io/github/v/tag/AsabaLazy/leinux?label=version)](https://github.com/AsabaLazy/leinux/tags)
[![Arch Repo](https://img.shields.io/badge/Arch_Linux-aslz-1793d1?logo=arch-linux&logoColor=white)](https://github.com/AsabaLazy/aur-ASLZ)
[![License](https://img.shields.io/github/license/AsabaLazy/leinux)](LICENSE)

[English](README.md) | [中文](README_zh-CN.md)

## 🚀 Introduction

Leinux is a lightweight, modern, native x86_64 Linux client for Leigod Accelerator built with Rust and GPUI (`gpui-kit` / `gpui-component`). It combines a native GPUI desktop interface, the `lgd` command-line tool, and a `cgroup v2` policy-routing daemon into a single ~38 MB binary.

> The current `gpui-ui` branch is an experimental UI rewrite: the control window has been migrated from GTK4/libadwaita to GPUI and currently enables the Wayland backend only. The background daemon, CLI, and per-process acceleration logic are unchanged.

Beyond one-click global acceleration, Leinux integrates directly with Steam Launch Options (`lgd %command%`) to isolate acceleration strictly to target game process trees, automatically resuming and pausing paid account time alongside game lifecycles.

## ✨ Features

- 🪶 **Native GPU-rendered experience** — rendered natively with GPUI (`gpui-kit` + `gpui-component`). No Electron. No WebView shell.
- 🎯 **Global or per-app acceleration** — choose "accelerate selected apps only" in the GPUI console and maintain a list of process names, executable names, or command-line keywords. Matching process trees enter the `leinux-games` cgroup and use the tunnel while other apps stay direct; global mode remains available.
- 🔄 **In-app service restart** — the app whitelist and acceleration scope persist alongside account and region settings; use the in-app "Restart Leinux Service" action to reset the daemon and core services without rebooting the computer.
- 💾 **Single-binary per-user install with automatic reuse** — the same `leinux` binary provides GUI, CLI, and daemon functionality; no extra `leinux-gui` directory or command is created. Opening the UI checks `~/.local/bin/leinux` and `~/.local/share/leinux/version.json`: first use shows an initialization installer; existing installs are reused, automatically updated when the running binary is newer, and never downgraded. Installation creates a user desktop entry and user icons without root privileges, and works from any working directory, the app menu, or the terminal `leinux` command.
- 🔐 **Polkit system-authorized service update** — when `/usr/bin/leinux` lags behind the GUI version, Preferences or the app-list error banner can invoke `pkexec` to show the desktop's standard Polkit authorization dialog, update the system daemon, and restart its services. Leinux never collects, stores, or logs administrator credentials.
- 🎮 **Steam & CLI process isolation** — add `lgd %command%` to Steam Launch Options (or run any command via `lgd [-a area] <cmd...>`) to route only the target process tree (including Proton/Wine child processes) via kernel `cgroup v2`, with zero memory injection or anti-cheat risk.
- ⏱️ **Automatic time management** — resumes official Leigod account hours on launch and automatically tears down the tunnel and pauses hours on game exit, manual stop, or system shutdown (`SIGTERM`).
- 🌐 **Dual-engine popup login** — one-click login popup compatible with both Chromium-based and Firefox-based browsers (including Flatpak editions), performing bare-metal device binding and automatic token renewal without the mobile app.
- 🌍 **Global region discovery, probing & node switching** — dynamically syncs all available regions across seven continents from the Leigod cloud, concurrently runs 3-round TCP probes (scoring median RTT, jitter, and packet loss while filtering TProxy false positives), and supports one-click node rotation (`--switch-node`).
- 🛡️ **Soft-router & LAN coexistence** — `LEIGOD_GUARD` netfilter rules automatically bypass LAN subnets, Fake-IP ranges (`198.18.0.0/15`), non-game DNS queries, and pre-existing connections.
- 🔒 **Sandboxed & telemetry-free** — runs under `systemd` strict filesystem protection (`ProtectSystem=strict`) with non-essential telemetry endpoints disabled.

## 🎮 Steam & CLI Usage

Add Leinux to any game's **Steam Launch Options** for automatic per-process acceleration and time pausing:

```bash
lgd %command%
```

To pin a specific game to a dedicated region (e.g., Japan `jp`, Taiwan `tw`, Korea `kr`), pass `-a`:

```bash
lgd -a jp %command%
```

| Command | Description |
| --- | --- |
| `lgd` | Start background services if needed and open the native GPUI control window. |
| `leinux --gui` | Check the per-user GUI install, initialize/update it when needed, and open the control window. |
| `leinux --gui-install` | Install or update the current binary to `~/.local/bin/leinux`. |
| `lgd [-a AREA] <CMD...>` | Run a command inside an isolated `cgroup v2` tunnel and pause account hours on exit. |
| `lgd --login` | Open the official browser popup to sign in, bind hardware, and sync credentials. |
| `lgd --list` | List all cloud-synced regions and node counts grouped by continent. |
| `lgd --start [AREA]` | Resume account hours and start global overseas acceleration (defaults to last region). |
| `lgd --switch-node` | Rotate to the next best node within the active region. |
| `lgd --pause` | Disconnect the tunnel and pause official Leigod account hours. |
| `lgd --stop` | Pause account hours and stop background `systemd` services. |
| `lgd --status` | Show daemon status, active tunnel mode, node latency, and remaining account hours. |
| `lgd --port <PORT>` | Update the local daemon port in `/etc/default/leinux` and restart the service. |

## ⬇️ Installation

### Arch Linux (`[aslz]` repository)

Add the `[aslz]` repository from [AsabaLazy/aur-ASLZ](https://github.com/AsabaLazy/aur-ASLZ) to `/etc/pacman.conf`, then install:

```bash
sudo pacman -Sy leinux-bin
```

### Generic Linux (Debian / Ubuntu / Fedora / Arch / openSUSE)

```bash
git clone https://github.com/AsabaLazy/leinux.git
cd leinux
sudo ./install.sh
```

### GPUI per-user GUI install

Run the built or downloaded `leinux` binary in a Wayland session (or `leinux --gui`). The first launch opens the initialization installer and installs the personal binary to `~/.local/bin/leinux`. For a non-interactive install:

```bash
./leinux --gui-install
```

After installation, run `leinux` from a new terminal; the desktop entry is
`~/.local/share/applications/io.github.asabalazy.leinux.desktop`, and the manifest is `~/.local/share/leinux/version.json`. Launching Leinux from an older extraction or any other directory reuses the installed version, automatically updating it only when the running binary is newer. Background acceleration services remain provided by `/usr/bin/leinux`.

## 📄 License

Original source code in this repository is licensed under the [MIT License](LICENSE). Proprietary Leigod runtime binaries (`acc-gw.router.amd64`) and IP databases (`ipdatacloud_country.xdb`) are fetched from official servers during installation/packaging and verified via SHA-256; see [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) for details.
