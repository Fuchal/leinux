# Agent Instructions

Native Rust + GPUI client (experimental `gpui-ui` branch), `lgd` CLI, and routing daemon (`--daemon`) for Leigod Accelerator on x86_64 Linux.

## Rules & Invariants

1. **Cloud CI & Release Distribution**: Prebuilt binaries are not committed to Git. Run checks via `.github/workflows/ci.yml` and publish tagged releases (`v<version>`) via `.github/workflows/release.yml`, which produces `leinux-v<version>-x86_64.tar.gz` + `SHA256SUMS` consumed by downstream `aur-ASLZ` (`leinux-bin`).
2. **Decoupled Versioning**: Client changes increment `Cargo.toml` `version` (`+0.0.01` base-10 while preserving SemVer/`pacman` integer order: e.g. `0.2.29 -> 0.2.30`, never `0.2.3` or leading-zero `0.3.01`). Never modify `assets/leigod/config/acc_version.ini` (`1.3.0.02`) or `BIN_SHA256`/`XDB_SHA256` in `install.sh` unless explicitly verifying an upstream Leigod core update.
3. **Core, Cgroup & Teardown**: Never implement client-side plain-HTTP self-updates for `acc-gw.router.amd64` (monitored via `.github/workflows/check-core.yml`). On `STOPACC` (`src/rpc.rs`), always let `acc-gw.router.amd64` tear down `tun_PC` before `leigod_cleanup_net.sh` to prevent `SIGSEGV`. Keep `CAP_SYS_NICE` + `/sys/fs/cgroup` writable in `assets/system/leinux.service` for cross-UID `cgroup.procs` migration, and never `rmdir /sys/fs/cgroup/leinux-games` (preserves kernel `xt_cgroup` inode).
4. **GPUI UI (gpui-ui branch)**: On the `gpui-ui` branch, `src/gui.rs` is implemented with GPUI Kit (`gpui-kit`, gpui-component). Keep the GUI on GPUI components/theme tokens and reuse the daemon HTTP API in `src/main.rs`; do not reintroduce GTK4/libadwaita dependencies on this branch.
   - App-list acceleration: `accel_scope` (`global` or `apps`) and `accelerated_apps` are persisted in `AccountConfig`; app mode must use the `leinux-games` cgroup so only matched processes are tunneled. Expose app selection through `/api/apps` and keep global mode opt-in.
   - In-app service restart: the GPUI maintenance action restarts `leinux.service` and `leinux-core.service` from the UI worker (`systemctl --no-ask-password restart ...`) so users never need to reboot the machine; whitelist/scope saves must be flushed before restarting, and `account.json` must retain them across UI, daemon, and system restarts.
5. **Account Time Safety**: Whenever live-testing acceleration (`--start`) on a machine with a bound Leigod account, immediately execute `leinux --pause` afterward and verify `已暂停` via `leinux --status` so paid hours are never left draining.
