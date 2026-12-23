use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::env;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{symlink, PermissionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{self, Command};
use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};
use std::time::{SystemTime, UNIX_EPOCH};

const APP_ID: &str = "io.github.asabalazy.leinux";
const DESKTOP_FILE_NAME: &str = "io.github.asabalazy.leinux.desktop";
const ICON_FILE_NAME: &str = "io.github.asabalazy.leinux.svg";
const SYMBOLIC_ICON_FILE_NAME: &str = "io.github.asabalazy.leinux-symbolic.svg";
const ICON_BYTES: &[u8] = include_bytes!("../assets/desktop/icons/io.github.asabalazy.leinux.svg");
const SYMBOLIC_ICON_BYTES: &[u8] =
    include_bytes!("../assets/desktop/icons/io.github.asabalazy.leinux-symbolic.svg");

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstallPaths {
    pub home: PathBuf,
    pub data_home: PathBuf,
    pub binary: PathBuf,
    pub bin_link: PathBuf,
    pub desktop_file: PathBuf,
    pub icon: PathBuf,
    pub symbolic_icon: PathBuf,
    pub manifest: PathBuf,
}

impl InstallPaths {
    pub fn discover() -> Result<Self, String> {
        let home = env::var_os("HOME")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .ok_or_else(|| "未设置 HOME，无法确定个人安装目录".to_string())?;
        if !home.is_absolute() {
            return Err(format!("HOME 必须是绝对路径：{}", home.display()));
        }
        let data_home = env::var_os("XDG_DATA_HOME")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .unwrap_or_else(|| home.join(".local/share"));
        Ok(Self::from_home(home, data_home))
    }

    pub fn from_home(home: impl Into<PathBuf>, data_home: impl Into<PathBuf>) -> Self {
        let home = home.into();
        let data_home = data_home.into();
        let opt_dir = home.join(".local/opt/leinux-gui");
        Self {
            binary: opt_dir.join("leinux"),
            manifest: opt_dir.join("version.json"),
            bin_link: home.join(".local/bin/leinux-gui"),
            desktop_file: data_home.join("applications").join(DESKTOP_FILE_NAME),
            icon: data_home
                .join("icons/hicolor/scalable/apps")
                .join(ICON_FILE_NAME),
            symbolic_icon: data_home
                .join("icons/hicolor/symbolic/apps")
                .join(SYMBOLIC_ICON_FILE_NAME),
            data_home,
            home,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct GuiManifest {
    pub version: String,
    pub installed_at: u64,
    #[serde(default)]
    pub source: String,
}

#[derive(Clone, Debug)]
pub struct InstalledGui {
    pub paths: InstallPaths,
    pub version: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LaunchPlan {
    RunMain,
    NeedsInstall { error: Option<String> },
    UseInstalled { version: String },
    UpdateAndUseInstalled { installed_version: String },
}

pub fn install_current_binary() -> Result<InstalledGui, String> {
    let source = env::current_exe().map_err(|e| format!("无法确定当前程序位置：{e}"))?;
    let source = fs::canonicalize(&source).unwrap_or(source);
    let paths = InstallPaths::discover()?;
    install_binary_to(&source, &paths, env!("CARGO_PKG_VERSION"))
}

fn install_binary_to(
    source: &Path,
    paths: &InstallPaths,
    version: &str,
) -> Result<InstalledGui, String> {
    if version.trim().is_empty() {
        return Err("安装版本号不能为空".into());
    }
    if !same_file(source, &paths.binary) {
        copy_file_atomic(source, &paths.binary, 0o755)?;
    } else {
        make_executable(&paths.binary)?;
    }

    let link_target = fs::canonicalize(&paths.binary)
        .map_err(|e| format!("无法解析已安装程序路径 {}：{e}", paths.binary.display()))?;
    replace_symlink(&link_target, &paths.bin_link)?;

    let desktop = desktop_entry(&link_target)?;
    write_file_atomic(&paths.desktop_file, desktop.as_bytes(), 0o644)?;
    write_file_atomic(&paths.icon, ICON_BYTES, 0o644)?;
    write_file_atomic(&paths.symbolic_icon, SYMBOLIC_ICON_BYTES, 0o644)?;

    let manifest = GuiManifest {
        version: version.to_string(),
        installed_at: unix_timestamp(),
        source: source.to_string_lossy().into_owned(),
    };
    let mut manifest_bytes =
        serde_json::to_vec_pretty(&manifest).map_err(|e| format!("生成安装清单失败：{e}"))?;
    manifest_bytes.push(b'\n');
    write_file_atomic(&paths.manifest, &manifest_bytes, 0o644)?;

    Ok(InstalledGui {
        paths: paths.clone(),
        version: version.to_string(),
    })
}

pub fn plan_launch(current_exe: &Path, current_version: &str, paths: &InstallPaths) -> LaunchPlan {
    if same_file(current_exe, &paths.binary) {
        return LaunchPlan::RunMain;
    }

    let manifest = match read_manifest(paths) {
        Ok(Some(manifest)) => manifest,
        Ok(None) => {
            let error = paths.binary.exists().then(|| {
                format!(
                    "检测到 {}，但缺少版本清单 {}，请重新安装",
                    paths.binary.display(),
                    paths.manifest.display()
                )
            });
            return LaunchPlan::NeedsInstall { error };
        }
        Err(error) => return LaunchPlan::NeedsInstall { error: Some(error) },
    };

    if !is_executable_file(&paths.binary) {
        return LaunchPlan::NeedsInstall {
            error: Some(format!(
                "已安装的 Leinux 不存在或不可执行：{}，请重新安装",
                paths.binary.display()
            )),
        };
    }

    if version_cmp(current_version, &manifest.version) == Ordering::Greater {
        LaunchPlan::UpdateAndUseInstalled {
            installed_version: manifest.version,
        }
    } else {
        LaunchPlan::UseInstalled {
            version: manifest.version,
        }
    }
}

pub fn exec_installed(binary: &Path) -> Result<(), String> {
    let error = Command::new(binary).arg("--gui").exec();
    Err(format!("启动已安装的 Leinux 失败：{error}"))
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

fn read_manifest(paths: &InstallPaths) -> Result<Option<GuiManifest>, String> {
    let content = match fs::read_to_string(&paths.manifest) {
        Ok(content) => content,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(format!(
                "读取安装清单 {} 失败：{error}",
                paths.manifest.display()
            ));
        }
    };
    let manifest: GuiManifest = serde_json::from_str(&content)
        .map_err(|error| format!("安装清单 {} 已损坏：{error}", paths.manifest.display()))?;
    if manifest.version.trim().is_empty() {
        return Err(format!("安装清单 {} 缺少版本号", paths.manifest.display()));
    }
    Ok(Some(manifest))
}

fn same_file(left: &Path, right: &Path) -> bool {
    match (fs::canonicalize(left), fs::canonicalize(right)) {
        (Ok(left), Ok(right)) => left == right,
        _ => left == right,
    }
}

fn is_executable_file(path: &Path) -> bool {
    fs::metadata(path)
        .is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
}

fn make_executable(path: &Path) -> Result<(), String> {
    let mut permissions = fs::metadata(path)
        .map_err(|error| format!("读取 {} 的权限失败：{error}", path.display()))?
        .permissions();
    permissions.set_mode(0o755);
    fs::set_permissions(path, permissions)
        .map_err(|error| format!("设置 {} 的执行权限失败：{error}", path.display()))
}

fn copy_file_atomic(source: &Path, destination: &Path, mode: u32) -> Result<(), String> {
    let mut input = File::open(source)
        .map_err(|error| format!("打开当前程序 {} 失败：{error}", source.display()))?;
    let parent = destination
        .parent()
        .ok_or_else(|| format!("无效的安装路径：{}", destination.display()))?;
    fs::create_dir_all(parent)
        .map_err(|error| format!("创建目录 {} 失败：{error}", parent.display()))?;
    let temp = temp_path_for(destination);
    let result = (|| -> Result<(), String> {
        let mut output = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)
            .map_err(|error| format!("创建临时文件 {} 失败：{error}", temp.display()))?;
        io::copy(&mut input, &mut output)
            .map_err(|error| format!("复制程序到 {} 失败：{error}", destination.display()))?;
        output
            .sync_all()
            .map_err(|error| format!("同步临时文件 {} 失败：{error}", temp.display()))?;
        drop(output);
        let permissions = fs::Permissions::from_mode(mode);
        fs::set_permissions(&temp, permissions)
            .map_err(|error| format!("设置 {} 的执行权限失败：{error}", temp.display()))?;
        fs::rename(&temp, destination)
            .map_err(|error| format!("替换 {} 失败：{error}", destination.display()))?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

fn write_file_atomic(destination: &Path, bytes: &[u8], mode: u32) -> Result<(), String> {
    let parent = destination
        .parent()
        .ok_or_else(|| format!("无效的安装路径：{}", destination.display()))?;
    fs::create_dir_all(parent)
        .map_err(|error| format!("创建目录 {} 失败：{error}", parent.display()))?;
    let temp = temp_path_for(destination);
    let result = (|| -> Result<(), String> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)
            .map_err(|error| format!("创建临时文件 {} 失败：{error}", temp.display()))?;
        file.write_all(bytes)
            .map_err(|error| format!("写入 {} 失败：{error}", destination.display()))?;
        file.sync_all()
            .map_err(|error| format!("同步 {} 失败：{error}", temp.display()))?;
        drop(file);
        fs::set_permissions(&temp, fs::Permissions::from_mode(mode))
            .map_err(|error| format!("设置 {} 的权限失败：{error}", temp.display()))?;
        fs::rename(&temp, destination)
            .map_err(|error| format!("替换 {} 失败：{error}", destination.display()))?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

fn replace_symlink(target: &Path, link: &Path) -> Result<(), String> {
    let parent = link
        .parent()
        .ok_or_else(|| format!("无效的软链接路径：{}", link.display()))?;
    fs::create_dir_all(parent)
        .map_err(|error| format!("创建目录 {} 失败：{error}", parent.display()))?;
    let temp = temp_path_for(link);
    symlink(target, &temp)
        .map_err(|error| format!("创建临时软链接 {} 失败：{error}", temp.display()))?;
    if let Err(error) = fs::rename(&temp, link) {
        let _ = fs::remove_file(&temp);
        return Err(format!("创建命令入口 {} 失败：{error}", link.display()));
    }
    Ok(())
}

fn temp_path_for(path: &Path) -> PathBuf {
    let counter = TEMP_COUNTER.fetch_add(1, AtomicOrdering::Relaxed);
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let mut name = path
        .file_name()
        .map(|name| name.to_os_string())
        .unwrap_or_else(|| "leinux".into());
    name.push(format!(".tmp.{}.{}.{}", process::id(), counter, nonce));
    path.with_file_name(name)
}

fn unix_timestamp() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn desktop_entry(binary: &Path) -> Result<String, String> {
    let executable = desktop_exec_arg(binary)?;
    Ok(format!(
        "[Desktop Entry]\n\
         Name=Leinux\n\
         Name[zh_CN]=Leinux (雷神加速器)\n\
         Comment=Native GPUI client for Leigod Accelerator on Linux\n\
         Exec={executable} --gui\n\
         Icon={APP_ID}\n\
         Terminal=false\n\
         Type=Application\n\
         Categories=Network;Game;\n\
         StartupWMClass={APP_ID}\n"
    ))
}

fn desktop_exec_arg(path: &Path) -> Result<String, String> {
    let value = path
        .to_str()
        .ok_or_else(|| format!("安装路径不是有效的 UTF-8：{}", path.display()))?;
    if value.chars().any(|ch| matches!(ch, '\n' | '\r')) {
        return Err(format!("安装路径不能包含换行符：{}", path.display()));
    }
    let mut escaped = String::with_capacity(value.len() + 8);
    for ch in value.chars() {
        match ch {
            '\\' => escaped.push_str("\\\\"),
            '"' => escaped.push_str("\\\""),
            '`' => escaped.push_str("\\`"),
            '$' => escaped.push_str("\\$"),
            '%' => escaped.push_str("%%"),
            _ => escaped.push(ch),
        }
    }
    Ok(format!("\"{escaped}\""))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};

    static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(label: &str) -> Self {
            let counter = TEST_COUNTER.fetch_add(1, AtomicOrdering::Relaxed);
            let path = env::temp_dir().join(format!(
                "leinux-gui-install-{label}-{}-{counter}",
                process::id()
            ));
            let _ = fs::remove_dir_all(&path);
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

    fn fake_binary(root: &Path, contents: &[u8]) -> PathBuf {
        let path = root.join("leinux-source");
        fs::write(&path, contents).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    #[test]
    fn compares_versions_numerically() {
        assert_eq!(version_cmp("0.2.30", "0.2.4"), Ordering::Greater);
        assert_eq!(version_cmp("0.2.31", "0.2.30"), Ordering::Greater);
        assert_eq!(version_cmp("0.2.30", "0.2.30"), Ordering::Equal);
        assert_eq!(version_cmp("0.2.30", "0.2.30.0"), Ordering::Equal);
        assert_eq!(version_cmp("0.2.29", "0.2.30"), Ordering::Less);
        assert_eq!(version_cmp("v0.2.31", "0.2.30"), Ordering::Greater);
    }

    #[test]
    fn installs_binary_links_desktop_icons_and_manifest() {
        let temp = TempDir::new("install");
        let home = temp.path().join("home with space");
        let data = temp.path().join("data with space");
        let paths = InstallPaths::from_home(&home, &data);
        let source = fake_binary(temp.path(), b"fake leinux binary");

        let installed = install_binary_to(&source, &paths, "0.2.31").unwrap();
        assert_eq!(installed.version, "0.2.31");
        assert_eq!(fs::read(&paths.binary).unwrap(), b"fake leinux binary");
        assert_eq!(
            fs::metadata(&paths.binary).unwrap().permissions().mode() & 0o777,
            0o755
        );
        assert_eq!(
            fs::read_link(&paths.bin_link).unwrap(),
            fs::canonicalize(&paths.binary).unwrap()
        );
        assert_eq!(fs::read(&paths.icon).unwrap(), ICON_BYTES);
        assert_eq!(fs::read(&paths.symbolic_icon).unwrap(), SYMBOLIC_ICON_BYTES);

        let desktop = fs::read_to_string(&paths.desktop_file).unwrap();
        let expected_exec = format!(
            "Exec={} --gui",
            desktop_exec_arg(&fs::canonicalize(&paths.binary).unwrap()).unwrap()
        );
        assert!(desktop.contains(&expected_exec), "{desktop}");
        assert!(desktop.contains(&format!("Icon={APP_ID}")));
        assert!(desktop.contains(&format!("StartupWMClass={APP_ID}")));

        let manifest = read_manifest(&paths).unwrap().unwrap();
        assert_eq!(manifest.version, "0.2.31");
        assert_eq!(manifest.source, source.to_string_lossy());

        let updated_source = fake_binary(temp.path(), b"updated fake binary");
        install_binary_to(&updated_source, &paths, "0.2.32").unwrap();
        assert_eq!(fs::read(&paths.binary).unwrap(), b"updated fake binary");
        assert_eq!(read_manifest(&paths).unwrap().unwrap().version, "0.2.32");
    }

    #[test]
    fn plans_first_install_update_and_reuse_without_downgrade() {
        let temp = TempDir::new("plan");
        let paths = InstallPaths::from_home(temp.path().join("home"), temp.path().join("data"));
        let source = fake_binary(temp.path(), b"source");

        assert_eq!(
            plan_launch(&source, "0.2.31", &paths),
            LaunchPlan::NeedsInstall { error: None }
        );

        install_binary_to(&source, &paths, "0.2.30").unwrap();
        assert_eq!(
            plan_launch(&source, "0.2.31", &paths),
            LaunchPlan::UpdateAndUseInstalled {
                installed_version: "0.2.30".into()
            }
        );
        assert_eq!(
            plan_launch(&source, "0.2.30", &paths),
            LaunchPlan::UseInstalled {
                version: "0.2.30".into()
            }
        );
        assert_eq!(
            plan_launch(&source, "0.2.29", &paths),
            LaunchPlan::UseInstalled {
                version: "0.2.30".into()
            }
        );
        assert_eq!(
            plan_launch(&paths.binary, "0.2.31", &paths),
            LaunchPlan::RunMain
        );
    }

    #[test]
    fn reports_incomplete_or_corrupt_install() {
        let temp = TempDir::new("broken");
        let paths = InstallPaths::from_home(temp.path().join("home"), temp.path().join("data"));
        let source = fake_binary(temp.path(), b"source");

        fs::create_dir_all(paths.binary.parent().unwrap()).unwrap();
        copy_file_atomic(&source, &paths.binary, 0o755).unwrap();
        assert!(matches!(
            plan_launch(&source, "0.2.31", &paths),
            LaunchPlan::NeedsInstall { error: Some(_) }
        ));

        write_file_atomic(&paths.manifest, b"{not json", 0o644).unwrap();
        assert!(matches!(
            plan_launch(&source, "0.2.31", &paths),
            LaunchPlan::NeedsInstall { error: Some(_) }
        ));

        write_file_atomic(
            &paths.manifest,
            br#"{"version":"0.2.30","installed_at":1,"source":""}"#,
            0o644,
        )
        .unwrap();
        fs::remove_file(&paths.binary).unwrap();
        assert!(matches!(
            plan_launch(&source, "0.2.31", &paths),
            LaunchPlan::NeedsInstall { error: Some(_) }
        ));
    }

    #[test]
    fn quotes_desktop_exec_arguments() {
        assert_eq!(
            desktop_exec_arg(Path::new("/tmp/a b/\"$`%\\leinux")).unwrap(),
            r#""/tmp/a b/\"\$\`%%\\leinux""#
        );
    }
}
