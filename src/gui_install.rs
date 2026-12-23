use sha2::{Digest, Sha256};
use std::cmp::Ordering;
use std::env;
use std::ffi::OsString;
use std::fs;
use std::io::Read;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

const PKEXEC_BIN: &str = "/usr/bin/pkexec";
const SYSTEM_BINARY: &str = "/usr/bin/leinux";
const SYSTEM_UPDATE_SCRIPT: &str = r#"set -eu
export PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin
tmp="$(mktemp /usr/bin/.leinux.new.XXXXXX)"
cleanup() { rm -f "$tmp"; }
trap cleanup EXIT HUP INT TERM
install -Dm755 "$1" "$tmp"
mv -f "$tmp" /usr/bin/leinux
echo LEINUX_BIN_UPDATED
trap - EXIT HUP INT TERM
systemctl restart leinux.service leinux-core.service
"#;
const INSTALL_SCRIPT: &[u8] = include_bytes!("../install.sh");
const RUNTIME_UNINSTALL_SCRIPT: &str = r#"set -eu
export PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin
systemctl stop leinux.service leinux-core.service 2>/dev/null || true
systemctl disable leinux.service leinux-core.service 2>/dev/null || true
rm -f /etc/systemd/system/leinux.service /etc/systemd/system/leinux-core.service
systemctl daemon-reload 2>/dev/null || true
systemctl reset-failed leinux.service leinux-core.service 2>/dev/null || true
rm -f /etc/default/leinux /usr/share/polkit-1/rules.d/50-leinux.rules
if [ -L /home/leigod ]; then rm -f /home/leigod; fi
rm -rf /opt/leigod
echo LEINUX_RUNTIME_REMOVED
"#;
const RUNTIME_FILES: &[(&str, &[u8], u32)] = &[
    (
        "assets/system/leinux.service",
        include_bytes!("../assets/system/leinux.service"),
        0o644,
    ),
    (
        "assets/system/leinux-core.service",
        include_bytes!("../assets/system/leinux-core.service"),
        0o644,
    ),
    (
        "assets/system/leinux.default",
        include_bytes!("../assets/system/leinux.default"),
        0o644,
    ),
    (
        "assets/system/50-leinux.rules",
        include_bytes!("../assets/system/50-leinux.rules"),
        0o644,
    ),
    (
        "assets/leigod/steamdeck_acc_monitor.sh",
        include_bytes!("../assets/leigod/steamdeck_acc_monitor.sh"),
        0o755,
    ),
    (
        "assets/leigod/fake_ps",
        include_bytes!("../assets/leigod/fake_ps"),
        0o755,
    ),
    (
        "assets/leigod/leigod_cleanup_net.sh",
        include_bytes!("../assets/leigod/leigod_cleanup_net.sh"),
        0o755,
    ),
    (
        "assets/leigod/fake_os-release",
        include_bytes!("../assets/leigod/fake_os-release"),
        0o644,
    ),
    (
        "assets/leigod/fake_product_name",
        include_bytes!("../assets/leigod/fake_product_name"),
        0o644,
    ),
    (
        "assets/leigod/fake_hosts",
        include_bytes!("../assets/leigod/fake_hosts"),
        0o644,
    ),
    (
        "assets/leigod/config/acc_version.ini",
        include_bytes!("../assets/leigod/config/acc_version.ini"),
        0o644,
    ),
    (
        "assets/leigod/config/accelerator.ini",
        include_bytes!("../assets/leigod/config/accelerator.ini"),
        0o644,
    ),
    (
        "assets/leigod/config/new_upgrade_conf.json",
        include_bytes!("../assets/leigod/config/new_upgrade_conf.json"),
        0o644,
    ),
    (
        "assets/desktop/io.github.asabalazy.leinux.desktop",
        include_bytes!("../assets/desktop/io.github.asabalazy.leinux.desktop"),
        0o644,
    ),
    (
        "assets/desktop/icons/io.github.asabalazy.leinux.svg",
        include_bytes!("../assets/desktop/icons/io.github.asabalazy.leinux.svg"),
        0o644,
    ),
    (
        "assets/desktop/icons/io.github.asabalazy.leinux-symbolic.svg",
        include_bytes!("../assets/desktop/icons/io.github.asabalazy.leinux-symbolic.svg"),
        0o644,
    ),
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LaunchPlan {
    RunSystem,
    SystemMissing,
    UseSystem {
        system_version: String,
        system_is_newer: bool,
    },
    UpdateSystem {
        system_version: Option<String>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RuntimeStatus {
    Current {
        version: String,
    },
    Missing,
    Outdated {
        installed: String,
        available: String,
    },
}

pub fn plan_launch(current_exe: &Path, current_version: &str) -> LaunchPlan {
    plan_launch_for_system(current_exe, current_version, &system_binary_path())
}

fn plan_launch_for_system(
    current_exe: &Path,
    current_version: &str,
    system_binary: &Path,
) -> LaunchPlan {
    if same_file(current_exe, system_binary) {
        return LaunchPlan::RunSystem;
    }
    if !system_binary.exists() {
        return LaunchPlan::SystemMissing;
    }
    let Some(system_version) = read_binary_version(system_binary) else {
        return LaunchPlan::UpdateSystem {
            system_version: None,
        };
    };
    match version_cmp(current_version, &system_version) {
        Ordering::Greater => LaunchPlan::UpdateSystem {
            system_version: Some(system_version),
        },
        Ordering::Less => LaunchPlan::UseSystem {
            system_version,
            system_is_newer: true,
        },
        Ordering::Equal => LaunchPlan::UseSystem {
            system_version,
            system_is_newer: false,
        },
    }
}

pub fn update_system_daemon() -> Result<(), String> {
    let source = current_binary_source()?;
    run_system_update_command(&pkexec_program(), &source)
}

pub fn exec_system_gui() -> Result<(), String> {
    let binary = system_binary_path();
    let error = Command::new(&binary).arg("--gui").exec();
    Err(format!(
        "启动系统 Leinux 失败（{}）：{error}",
        binary.display()
    ))
}

pub fn runtime_environment_present() -> bool {
    let (base, systemd) = runtime_root_paths();
    required_runtime_files_present(&base, &systemd)
}

pub fn runtime_environment_status() -> RuntimeStatus {
    let (base, systemd) = runtime_root_paths();
    runtime_status_at(
        &base,
        &systemd,
        &embedded_runtime_version(),
        &embedded_install_hash("BIN_SHA256"),
        &embedded_install_hash("XDB_SHA256"),
    )
}

fn runtime_root_paths() -> (PathBuf, PathBuf) {
    #[cfg(debug_assertions)]
    {
        let base = env::var_os("LEINUX_RUNTIME_BASE")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/opt/leigod"));
        let systemd = env::var_os("LEINUX_RUNTIME_SYSTEMD_DIR")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/etc/systemd/system"));
        (base, systemd)
    }
    #[cfg(not(debug_assertions))]
    {
        (
            PathBuf::from("/opt/leigod"),
            PathBuf::from("/etc/systemd/system"),
        )
    }
}

pub fn embedded_runtime_version() -> String {
    parse_ini_version(include_str!("../assets/leigod/config/acc_version.ini"))
        .unwrap_or_else(|| "0.0.0.0".to_string())
}

fn required_runtime_files_present(base: &Path, systemd_dir: &Path) -> bool {
    base.join("acc-gw.router.amd64").is_file()
        && base.join("config/ipdatacloud_country.xdb").is_file()
        && base.join("config/acc_version.ini").is_file()
        && base.join("steamdeck_acc_monitor.sh").is_file()
        && systemd_dir.join("leinux.service").is_file()
        && systemd_dir.join("leinux-core.service").is_file()
}

fn runtime_status_at(
    base: &Path,
    systemd_dir: &Path,
    available_version: &str,
    core_hash: &str,
    xdb_hash: &str,
) -> RuntimeStatus {
    if !required_runtime_files_present(base, systemd_dir) {
        return RuntimeStatus::Missing;
    }
    let available = available_version.trim().to_string();
    let installed = fs::read_to_string(base.join("config/acc_version.ini"))
        .ok()
        .and_then(|text| parse_ini_version(&text));
    let hashes_match = !core_hash.is_empty()
        && !xdb_hash.is_empty()
        && sha256_file(&base.join("acc-gw.router.amd64"))
            .is_some_and(|hash| hash.eq_ignore_ascii_case(core_hash))
        && sha256_file(&base.join("config/ipdatacloud_country.xdb"))
            .is_some_and(|hash| hash.eq_ignore_ascii_case(xdb_hash));
    if let Some(installed) = installed {
        return match version_cmp(&installed, &available) {
            Ordering::Greater => RuntimeStatus::Current { version: installed },
            Ordering::Less => RuntimeStatus::Outdated {
                installed,
                available,
            },
            Ordering::Equal if hashes_match => RuntimeStatus::Current { version: installed },
            Ordering::Equal => RuntimeStatus::Outdated {
                installed,
                available,
            },
        };
    }
    if hashes_match {
        RuntimeStatus::Current { version: available }
    } else {
        RuntimeStatus::Outdated {
            installed: "未知".into(),
            available,
        }
    }
}

fn parse_ini_version(content: &str) -> Option<String> {
    content.lines().find_map(|line| {
        let value = line.trim().strip_prefix("version=")?.trim();
        (!value.is_empty()).then(|| value.to_string())
    })
}

fn embedded_install_hash(name: &str) -> String {
    let script = std::str::from_utf8(INSTALL_SCRIPT).unwrap_or("");
    script
        .lines()
        .find_map(|line| {
            let value = line.trim().strip_prefix(name)?.strip_prefix('=')?;
            Some(value.trim().trim_matches(['"', '\'']).to_string())
        })
        .unwrap_or_default()
}

fn sha256_file(path: &Path) -> Option<String> {
    let mut file = fs::File::open(path).ok()?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer).ok()?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Some(hex_encode(&hasher.finalize()))
}

fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut output = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        output.push(HEX[(byte >> 4) as usize] as char);
        output.push(HEX[(byte & 0x0f) as usize] as char);
    }
    output
}

pub fn install_runtime_environment() -> Result<(), String> {
    let source = current_binary_source()?;
    let bundle = create_runtime_install_bundle(&source)?;
    let script = bundle.join("install.sh");
    let result = run_pkexec_runtime_install(&pkexec_program(), &script);
    let _ = fs::remove_dir_all(&bundle);
    result
}

pub fn uninstall_runtime_environment() -> Result<(), String> {
    run_pkexec_runtime_uninstall(&pkexec_program())
}

fn create_runtime_install_bundle(source: &Path) -> Result<PathBuf, String> {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let root = env::temp_dir().join(format!(
        "leinux-runtime-install-{}-{nonce}",
        std::process::id()
    ));
    fs::DirBuilder::new()
        .mode(0o700)
        .create(&root)
        .map_err(|error| format!("创建运行时安装临时目录失败：{error}"))?;

    let result = (|| -> Result<(), String> {
        write_bundle_file(&root.join("install.sh"), INSTALL_SCRIPT, 0o644)?;
        for (relative, bytes, mode) in RUNTIME_FILES {
            write_bundle_file(&root.join(relative), bytes, *mode)?;
        }
        let binary = root.join("leinux");
        fs::copy(source, &binary)
            .map_err(|error| format!("复制当前 Leinux 二进制到临时目录失败：{error}"))?;
        fs::set_permissions(&binary, fs::Permissions::from_mode(0o755))
            .map_err(|error| format!("设置临时二进制权限失败：{error}"))?;
        Ok(())
    })();
    if let Err(error) = result {
        let _ = fs::remove_dir_all(&root);
        return Err(error);
    }
    Ok(root)
}

fn write_bundle_file(path: &Path, bytes: &[u8], mode: u32) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("创建临时目录 {} 失败：{error}", parent.display()))?;
    }
    fs::write(path, bytes)
        .map_err(|error| format!("写入临时文件 {} 失败：{error}", path.display()))?;
    fs::set_permissions(path, fs::Permissions::from_mode(mode))
        .map_err(|error| format!("设置临时文件 {} 权限失败：{error}", path.display()))
}

fn run_pkexec_runtime_install(pkexec: &Path, script: &Path) -> Result<(), String> {
    let output = Command::new(pkexec)
        .arg("/bin/sh")
        .arg(script)
        .env("LANG", "C")
        .env("LC_ALL", "C")
        .output()
        .map_err(|error| format!("无法启动 pkexec 系统授权：{error}"))?;
    if output.status.success() {
        return Ok(());
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    Err(describe_runtime_install_failure(
        &stderr,
        &stdout,
        output.status.code(),
    ))
}

fn runtime_uninstall_args() -> Vec<OsString> {
    vec![
        "/bin/sh".into(),
        "-c".into(),
        RUNTIME_UNINSTALL_SCRIPT.into(),
    ]
}

fn run_pkexec_runtime_uninstall(pkexec: &Path) -> Result<(), String> {
    let output = Command::new(pkexec)
        .args(runtime_uninstall_args())
        .env("LANG", "C")
        .env("LC_ALL", "C")
        .output()
        .map_err(|error| format!("无法启动 pkexec 系统授权：{error}"))?;
    if output.status.success() {
        return Ok(());
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    Err(describe_runtime_uninstall_failure(
        &stderr,
        &stdout,
        output.status.code(),
    ))
}

fn describe_runtime_install_failure(stderr: &str, stdout: &str, exit_code: Option<i32>) -> String {
    describe_runtime_failure(
        stderr,
        stdout,
        exit_code,
        "系统授权已取消，运行时环境未安装",
        "系统授权失败或未通过，运行时环境未安装",
        "运行时环境安装失败",
    )
}

fn describe_runtime_uninstall_failure(
    stderr: &str,
    stdout: &str,
    exit_code: Option<i32>,
) -> String {
    describe_runtime_failure(
        stderr,
        stdout,
        exit_code,
        "系统授权已取消，运行时依赖未卸载",
        "系统授权失败或未通过，运行时依赖未卸载",
        "卸载运行时依赖失败",
    )
}

fn describe_runtime_failure(
    stderr: &str,
    stdout: &str,
    exit_code: Option<i32>,
    cancelled: &str,
    auth_failed: &str,
    failed_prefix: &str,
) -> String {
    let stderr = stderr.trim();
    let stdout = stdout.trim();
    let combined = if stderr.is_empty() { stdout } else { stderr };
    let lower = combined.to_ascii_lowercase();
    if lower.contains("no authentication agent")
        || lower.contains("could not find a graphical authentication agent")
    {
        return "当前会话没有可用的系统授权代理（Polkit agent），无法弹出系统授权窗口".into();
    }
    if exit_code == Some(126) || lower.contains("request dismissed") {
        return cancelled.into();
    }
    if exit_code == Some(127)
        || lower.contains("not authorized")
        || lower.contains("authentication failed")
    {
        return auth_failed.into();
    }
    let detail = combined
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .map(str::trim)
        .unwrap_or("");
    let detail: String = detail.chars().take(300).collect();
    if detail.is_empty() {
        format!("{failed_prefix}，请检查网络、包管理器输出或系统日志")
    } else {
        format!("{failed_prefix}：{detail}")
    }
}

fn system_binary_path() -> PathBuf {
    #[cfg(debug_assertions)]
    if let Some(path) = env::var_os("LEINUX_SYSTEM_BINARY").filter(|value| !value.is_empty()) {
        return PathBuf::from(path);
    }
    PathBuf::from(SYSTEM_BINARY)
}

fn current_binary_source() -> Result<PathBuf, String> {
    let source = env::current_exe().map_err(|e| format!("无法确定当前程序位置：{e}"))?;
    Ok(fs::canonicalize(&source).unwrap_or(source))
}

fn pkexec_program() -> PathBuf {
    for candidate in ["/usr/bin/pkexec", "/bin/pkexec"] {
        if Path::new(candidate).is_file() {
            return PathBuf::from(candidate);
        }
    }
    PathBuf::from(PKEXEC_BIN)
}

fn system_update_args(source: &Path) -> Vec<OsString> {
    vec![
        "/bin/sh".into(),
        "-c".into(),
        SYSTEM_UPDATE_SCRIPT.into(),
        "leinux-system-update".into(),
        source.as_os_str().to_os_string(),
    ]
}

fn run_system_update_command(pkexec: &Path, source: &Path) -> Result<(), String> {
    let output = Command::new(pkexec)
        .args(system_update_args(source))
        .env("LANG", "C")
        .env("LC_ALL", "C")
        .output()
        .map_err(|error| format!("无法启动 pkexec 系统授权：{error}"))?;
    if output.status.success() {
        return Ok(());
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    Err(describe_pkexec_failure(
        &stderr,
        &stdout,
        output.status.code(),
    ))
}

fn describe_pkexec_failure(stderr: &str, stdout: &str, exit_code: Option<i32>) -> String {
    let stderr = stderr.trim();
    let stdout = stdout.trim();
    let combined = if stderr.is_empty() { stdout } else { stderr };
    let lower = combined.to_ascii_lowercase();
    let detail = combined
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .map(str::trim)
        .unwrap_or("");
    let detail: String = detail.chars().take(240).collect();
    if stdout.contains("LEINUX_BIN_UPDATED") {
        return if detail.is_empty() {
            "系统二进制已更新，但重启 Leinux 服务失败".into()
        } else {
            format!("系统二进制已更新，但重启 Leinux 服务失败：{detail}")
        };
    }
    if lower.contains("no authentication agent")
        || lower.contains("could not find a graphical authentication agent")
    {
        return "当前会话没有可用的系统授权代理（Polkit agent），无法弹出系统授权窗口".into();
    }
    if exit_code == Some(126) || lower.contains("request dismissed") {
        return "系统授权已取消，系统服务未更新".into();
    }
    if exit_code == Some(127)
        || lower.contains("not authorized")
        || lower.contains("authentication failed")
    {
        return "系统授权失败或未通过，系统服务未更新".into();
    }
    if detail.is_empty() {
        "系统服务更新失败，请检查系统授权或系统日志".into()
    } else {
        format!("系统服务更新失败：{detail}")
    }
}

fn read_binary_version(binary: &Path) -> Option<String> {
    let output = Command::new(binary).arg("--version").output().ok()?;
    if !output.status.success() {
        return None;
    }
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    text.push(' ');
    text.push_str(&String::from_utf8_lossy(&output.stderr));
    text.split_whitespace()
        .rev()
        .find(|token| {
            let trimmed = token.trim_start_matches(['v', 'V']);
            trimmed.chars().next().is_some_and(|ch| ch.is_ascii_digit())
        })
        .map(str::to_string)
}

pub fn version_cmp(left: &str, right: &str) -> Ordering {
    let left = version_parts(left);
    let right = version_parts(right);
    for index in 0..left.len().max(right.len()) {
        let ordering = left
            .get(index)
            .copied()
            .unwrap_or(0)
            .cmp(&right.get(index).copied().unwrap_or(0));
        if ordering != Ordering::Equal {
            return ordering;
        }
    }
    Ordering::Equal
}

fn version_parts(version: &str) -> Vec<u64> {
    version
        .trim()
        .trim_start_matches(['v', 'V'])
        .split('.')
        .map(|part| {
            let digits: String = part.chars().take_while(char::is_ascii_digit).collect();
            digits.parse().unwrap_or(0)
        })
        .collect()
}

fn same_file(left: &Path, right: &Path) -> bool {
    match (fs::canonicalize(left), fs::canonicalize(right)) {
        (Ok(left), Ok(right)) => left == right,
        _ => left == right,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};
    use std::time::{SystemTime, UNIX_EPOCH};

    static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(label: &str) -> Self {
            let counter = TEST_COUNTER.fetch_add(1, AtomicOrdering::Relaxed);
            let nonce = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos();
            let path = env::temp_dir().join(format!(
                "leinux-system-plan-{label}-{}-{counter}-{nonce}",
                std::process::id()
            ));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn fake_version_binary(root: &Path, name: &str, output: &str, status: i32) -> PathBuf {
        let path = root.join(name);
        let script = format!("#!/bin/sh\nprintf '%s\\n' '{output}'\nexit {status}\n");
        fs::write(&path, script).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    #[test]
    fn compares_versions_numerically() {
        assert_eq!(version_cmp("0.2.30", "0.2.4"), Ordering::Greater);
        assert_eq!(version_cmp("0.2.35", "0.2.33"), Ordering::Greater);
        assert_eq!(version_cmp("0.2.33", "0.2.33"), Ordering::Equal);
        assert_eq!(version_cmp("0.2.33", "0.2.33.0"), Ordering::Equal);
        assert_eq!(version_cmp("0.2.32", "0.2.33"), Ordering::Less);
        assert_eq!(version_cmp("v0.2.35", "0.2.33"), Ordering::Greater);
    }

    #[test]
    fn plans_system_launch_and_update_cases() {
        let temp = TempDir::new("plan");
        let source = temp.path().join("source-leinux");
        fs::write(&source, b"source").unwrap();
        let system = fake_version_binary(temp.path(), "system-leinux", "leinux 0.2.33", 0);

        assert_eq!(
            plan_launch_for_system(&system, "0.2.35", &system),
            LaunchPlan::RunSystem
        );
        assert_eq!(
            plan_launch_for_system(&source, "0.2.35", &system),
            LaunchPlan::UpdateSystem {
                system_version: Some("0.2.33".into())
            }
        );
        assert_eq!(
            plan_launch_for_system(&source, "0.2.33", &system),
            LaunchPlan::UseSystem {
                system_version: "0.2.33".into(),
                system_is_newer: false
            }
        );
        assert_eq!(
            plan_launch_for_system(&source, "0.2.32", &system),
            LaunchPlan::UseSystem {
                system_version: "0.2.33".into(),
                system_is_newer: true
            }
        );
        assert_eq!(
            plan_launch_for_system(&source, "0.2.35", &temp.path().join("missing")),
            LaunchPlan::SystemMissing
        );
    }

    #[test]
    fn treats_unreadable_system_version_as_need_update() {
        let temp = TempDir::new("unknown");
        let source = temp.path().join("source-leinux");
        fs::write(&source, b"source").unwrap();
        let system = fake_version_binary(temp.path(), "broken-leinux", "not a version", 1);
        assert_eq!(
            plan_launch_for_system(&source, "0.2.35", &system),
            LaunchPlan::UpdateSystem {
                system_version: None
            }
        );
    }

    #[test]
    fn system_update_uses_pkexec_with_positional_source() {
        let source = Path::new("/home/chen/文档/leinux/target/release/leinux");
        let args = system_update_args(source);
        assert_eq!(args[0], "/bin/sh");
        assert_eq!(args[1], "-c");
        assert_eq!(args[2], SYSTEM_UPDATE_SCRIPT);
        assert!(SYSTEM_UPDATE_SCRIPT.contains("install -Dm755 \"$1\" \"$tmp\""));
        assert!(SYSTEM_UPDATE_SCRIPT.contains("/usr/bin/leinux"));
        assert_eq!(args.last().unwrap(), source.as_os_str());

        let temp = TempDir::new("pkexec-run");
        let source = temp.path().join("leinux source $1");
        fs::write(&source, b"source").unwrap();
        let args_file = temp.path().join("args.txt");
        let fake_pkexec = temp.path().join("fake-pkexec");
        let script = format!(
            "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}'\n",
            args_file.display()
        );
        fs::write(&fake_pkexec, script).unwrap();
        fs::set_permissions(&fake_pkexec, fs::Permissions::from_mode(0o755)).unwrap();

        run_system_update_command(&fake_pkexec, &source).unwrap();

        let args = fs::read_to_string(&args_file).unwrap();
        assert!(args.contains(source.to_str().unwrap()), "{args}");
        assert!(args.contains("/bin/sh"), "{args}");
    }

    #[test]
    fn maps_pkexec_failures_to_actionable_messages() {
        assert_eq!(
            describe_pkexec_failure(
                "Error executing command as another user: Request dismissed",
                "",
                Some(126)
            ),
            "系统授权已取消，系统服务未更新"
        );
        assert!(describe_pkexec_failure(
            "Failed to restart leinux.service",
            "LEINUX_BIN_UPDATED\n",
            Some(1)
        )
        .contains("系统二进制已更新"));
        assert_eq!(
            describe_pkexec_failure("", "", Some(127)),
            "系统授权失败或未通过，系统服务未更新"
        );
        assert_eq!(
            describe_pkexec_failure("No authentication agent found", "", Some(127)),
            "当前会话没有可用的系统授权代理（Polkit agent），无法弹出系统授权窗口"
        );
    }

    #[test]
    fn runtime_install_bundle_contains_assets_and_current_binary() {
        let temp = TempDir::new("runtime-bundle");
        let source = temp.path().join("leinux-source");
        fs::write(&source, b"runtime test binary").unwrap();

        let bundle = create_runtime_install_bundle(&source).unwrap();
        assert_eq!(
            fs::metadata(&bundle).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(fs::read(bundle.join("install.sh")).unwrap(), INSTALL_SCRIPT);
        assert_eq!(
            fs::read(bundle.join("leinux")).unwrap(),
            b"runtime test binary"
        );
        assert_eq!(
            fs::metadata(bundle.join("leinux"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o755
        );
        for (relative, bytes, mode) in RUNTIME_FILES {
            let path = bundle.join(relative);
            assert_eq!(fs::read(&path).unwrap(), *bytes, "{relative}");
            assert_eq!(
                fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                *mode,
                "{relative}"
            );
        }
        let _ = fs::remove_dir_all(&bundle);
    }

    #[test]
    fn maps_runtime_install_failures() {
        assert_eq!(
            describe_runtime_install_failure(
                "Error executing command as another user: Request dismissed",
                "",
                Some(126)
            ),
            "系统授权已取消，运行时环境未安装"
        );
        assert!(describe_runtime_install_failure(
            "E: Unable to locate package curl",
            "",
            Some(100)
        )
        .contains("运行时环境安装失败：E: Unable to locate package curl"));
    }

    #[test]
    fn runtime_uninstall_is_scoped_and_preserves_app_and_user_config() {
        let args = runtime_uninstall_args();
        assert_eq!(args[0], "/bin/sh");
        assert_eq!(args[1], "-c");
        assert_eq!(args[2], RUNTIME_UNINSTALL_SCRIPT);
        assert!(
            RUNTIME_UNINSTALL_SCRIPT.contains("systemctl stop leinux.service leinux-core.service")
        );
        assert!(RUNTIME_UNINSTALL_SCRIPT
            .contains("systemctl disable leinux.service leinux-core.service"));
        assert!(RUNTIME_UNINSTALL_SCRIPT.contains("/etc/systemd/system/leinux.service"));
        assert!(RUNTIME_UNINSTALL_SCRIPT.contains("rm -rf /opt/leigod"));
        assert!(!RUNTIME_UNINSTALL_SCRIPT.contains("/usr/bin/leinux"));
        assert!(!RUNTIME_UNINSTALL_SCRIPT.contains("/var/lib/leigod"));
        assert!(!RUNTIME_UNINSTALL_SCRIPT.contains("/usr/share/applications"));
    }

    #[test]
    fn maps_runtime_uninstall_failures() {
        assert_eq!(
            describe_runtime_uninstall_failure(
                "Error executing command as another user: Request dismissed",
                "",
                Some(126)
            ),
            "系统授权已取消，运行时依赖未卸载"
        );
        assert!(
            describe_runtime_uninstall_failure("failed to stop leinux.service", "", Some(1))
                .contains("卸载运行时依赖失败：failed to stop leinux.service")
        );
    }

    fn setup_runtime_fixture(
        root: &Path,
        version: &str,
        core: &[u8],
        xdb: &[u8],
    ) -> (PathBuf, PathBuf, String, String) {
        let base = root.join("opt/leigod");
        let systemd = root.join("etc/systemd/system");
        fs::create_dir_all(base.join("config")).unwrap();
        fs::create_dir_all(&systemd).unwrap();
        fs::write(base.join("acc-gw.router.amd64"), core).unwrap();
        fs::write(base.join("config/ipdatacloud_country.xdb"), xdb).unwrap();
        fs::write(base.join("steamdeck_acc_monitor.sh"), b"#!/bin/sh\n").unwrap();
        fs::write(
            base.join("config/acc_version.ini"),
            format!("[info]\nversion={version}\n"),
        )
        .unwrap();
        fs::write(systemd.join("leinux.service"), b"unit").unwrap();
        fs::write(systemd.join("leinux-core.service"), b"unit").unwrap();
        (
            base,
            systemd,
            hex_encode(&Sha256::digest(core)),
            hex_encode(&Sha256::digest(xdb)),
        )
    }

    #[test]
    fn detects_missing_current_outdated_and_newer_runtime() {
        let temp = TempDir::new("runtime-status");
        let missing = runtime_status_at(
            &temp.path().join("missing"),
            &temp.path().join("missing-units"),
            "1.3.0.02",
            "abc",
            "def",
        );
        assert_eq!(missing, RuntimeStatus::Missing);

        let fixture = temp.path().join("current");
        let (base, systemd, core_hash, xdb_hash) =
            setup_runtime_fixture(&fixture, "1.3.0.02", b"core-v1", b"xdb-v1");
        assert_eq!(
            runtime_status_at(&base, &systemd, "1.3.0.02", &core_hash, &xdb_hash),
            RuntimeStatus::Current {
                version: "1.3.0.02".into()
            }
        );

        fs::write(
            base.join("config/acc_version.ini"),
            "[info]\nversion=1.2.9\n",
        )
        .unwrap();
        assert_eq!(
            runtime_status_at(&base, &systemd, "1.3.0.02", &core_hash, &xdb_hash),
            RuntimeStatus::Outdated {
                installed: "1.2.9".into(),
                available: "1.3.0.02".into()
            }
        );

        let fixture = temp.path().join("outdated-hash");
        let (base, systemd, core_hash, xdb_hash) =
            setup_runtime_fixture(&fixture, "1.3.0.02", b"core-new", b"xdb-new");
        assert_eq!(
            runtime_status_at(
                &base,
                &systemd,
                "1.3.0.02",
                &hex_encode(&Sha256::digest(b"core-old")),
                &xdb_hash
            ),
            RuntimeStatus::Outdated {
                installed: "1.3.0.02".into(),
                available: "1.3.0.02".into()
            }
        );
        assert_eq!(
            runtime_status_at(&base, &systemd, "1.3.0.02", &core_hash, &xdb_hash),
            RuntimeStatus::Current {
                version: "1.3.0.02".into()
            }
        );

        fs::write(
            base.join("config/acc_version.ini"),
            "[info]\nversion=1.4.0.00\n",
        )
        .unwrap();
        assert_eq!(
            runtime_status_at(&base, &systemd, "1.3.0.02", "mismatch", "mismatch"),
            RuntimeStatus::Current {
                version: "1.4.0.00".into()
            }
        );
    }

    #[test]
    fn embedded_runtime_metadata_is_present() {
        assert!(!embedded_runtime_version().is_empty());
        assert_eq!(embedded_install_hash("BIN_SHA256").len(), 64);
        assert_eq!(embedded_install_hash("XDB_SHA256").len(), 64);
    }
}
