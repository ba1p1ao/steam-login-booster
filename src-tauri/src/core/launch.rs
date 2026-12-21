use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use super::util::{data_dir, timestamp_compact, timestamp_iso};

#[derive(Clone, Debug)]
pub struct LaunchTarget {
    pub kind: &'static str, // "shortcut" | "run"
    pub display: String,
    pub target: String,
    pub arguments: String,
    pub run_name: String,
    pub command: String,
    pub raw: String,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct TargetInfo {
    pub kind: String,
    pub display: String,
    pub target: String,
    pub arguments: String,
    pub has_websocket: bool,
}

impl LaunchTarget {
    pub fn info(&self) -> TargetInfo {
        TargetInfo {
            kind: self.kind.to_string(),
            display: self.display.clone(),
            target: self.target.clone(),
            arguments: self.arguments.clone(),
            has_websocket: has_websocket_arg(&self.arguments),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct WsSummary {
    #[serde(default)]
    pub files: usize,
    #[serde(default)]
    pub patched: Vec<String>,
    #[serde(default)]
    pub already: Vec<String>,
    #[serde(default)]
    pub failed: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct RestoreSummary {
    #[serde(default)]
    pub restored: Vec<String>,
    #[serde(default)]
    pub failed: Vec<String>,
}

// ---------------------------------------------------------------------------
// 启动参数处理
// ---------------------------------------------------------------------------

pub fn has_websocket_arg(args: &str) -> bool {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)(^|\s)-(websocket|tcp)(\s|$)").unwrap())
        .is_match(args)
}

pub fn add_websocket_arg(args: &str) -> String {
    static RE: OnceLock<Regex> = OnceLock::new();
    let already = RE
        .get_or_init(|| Regex::new(r"(?i)(^|\s)-websocket(\s|$)").unwrap())
        .is_match(args);
    if already {
        return args.to_string();
    }
    let trimmed = args.trim();
    if trimmed.is_empty() {
        "-websocket".to_string()
    } else {
        format!("{trimmed} -websocket")
    }
}

pub fn remove_websocket_arg(args: &str) -> String {
    static RE1: OnceLock<Regex> = OnceLock::new();
    static RE2: OnceLock<Regex> = OnceLock::new();
    let re1 = RE1.get_or_init(|| Regex::new(r"(?i)(^|\s)-websocket(\s|$)").unwrap());
    let re2 = RE2.get_or_init(|| Regex::new(r"\s{2,}").unwrap());
    let replaced = re1.replace_all(args, " ");
    re2.replace_all(&replaced, " ").trim().to_string()
}

// ---------------------------------------------------------------------------
// .lnk 快捷方式读写（COM IShellLinkW）
// ---------------------------------------------------------------------------

struct ComGuard;

impl ComGuard {
    fn new() -> Self {
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(
                None,
                windows::Win32::System::Com::COINIT_APARTMENTTHREADED,
            );
        }
        ComGuard
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        unsafe {
            windows::Win32::System::Com::CoUninitialize();
        }
    }
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn wide_buf_to_string(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

fn read_lnk(path: &Path) -> Result<(String, String), String> {
    use windows::core::{Interface, PCWSTR};
    use windows::Win32::System::Com::{CoCreateInstance, IPersistFile, CLSCTX_INPROC_SERVER, STGM_READ};
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};

    let _guard = ComGuard::new();
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)
            .map_err(|e| e.to_string())?;
        let file: IPersistFile = link.cast().map_err(|e| e.to_string())?;
        let w = to_wide(&path.to_string_lossy());
        file.Load(PCWSTR(w.as_ptr()), STGM_READ)
            .map_err(|e| e.to_string())?;

        let mut buf = vec![0u16; 32768];
        link.GetPath(&mut buf, std::ptr::null_mut(), 0)
            .map_err(|e| e.to_string())?;
        let target = wide_buf_to_string(&buf);

        let mut abuf = vec![0u16; 32768];
        let _ = link.GetArguments(&mut abuf);
        let args = wide_buf_to_string(&abuf);
        Ok((target, args))
    }
}

fn write_lnk_args(path: &Path, args: &str) -> Result<(), String> {
    use windows::core::{Interface, PCWSTR};
    use windows::Win32::System::Com::{CoCreateInstance, IPersistFile, CLSCTX_INPROC_SERVER, STGM_READ};
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};

    let _guard = ComGuard::new();
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)
            .map_err(|e| e.to_string())?;
        let file: IPersistFile = link.cast().map_err(|e| e.to_string())?;
        let w = to_wide(&path.to_string_lossy());
        file.Load(PCWSTR(w.as_ptr()), STGM_READ)
            .map_err(|e| e.to_string())?;
        let wa = to_wide(args);
        link.SetArguments(PCWSTR(wa.as_ptr()))
            .map_err(|e| e.to_string())?;
        file.Save(PCWSTR(w.as_ptr()), true)
            .map_err(|e| e.to_string())?;
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// 枚举启动入口（快捷方式 + HKCU Run 启动项）
// ---------------------------------------------------------------------------

fn normalize_path(p: &Path) -> String {
    let full = fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let s = full.to_string_lossy().to_string();
    let s = s.strip_prefix(r"\\?\").unwrap_or(&s).to_string();
    s.trim_end_matches('\\').to_lowercase()
}

fn expand_env_vars(input: &str) -> String {
    let mut out = String::new();
    let mut rest = input;
    while let Some(i) = rest.find('%') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        if let Some(j) = after.find('%') {
            let var = &after[..j];
            if let Ok(v) = std::env::var(var) {
                out.push_str(&v);
            } else {
                out.push('%');
                out.push_str(var);
                out.push('%');
            }
            rest = &after[j + 1..];
        } else {
            out.push_str(&rest[i..]);
            rest = "";
            break;
        }
    }
    out.push_str(rest);
    out
}

fn shell_folder(hive: &winreg::RegKey, value_name: &str) -> Option<PathBuf> {
    for sub in [
        "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\User Shell Folders",
        "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Shell Folders",
    ] {
        if let Ok(k) = hive.open_subkey(sub) {
            if let Ok(v) = k.get_value::<String, _>(value_name) {
                let trimmed = v.trim_end_matches('\0').trim();
                if !trimmed.is_empty() {
                    let expanded = expand_env_vars(trimmed);
                    if !expanded.is_empty() {
                        return Some(PathBuf::from(expanded));
                    }
                }
            }
        }
    }
    None
}

/// 需要扫描的快捷方式目录及递归深度（与 PowerShell 版一致）。
fn scan_dirs() -> Vec<(PathBuf, usize)> {
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    use winreg::RegKey;

    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let mut list: Vec<(PathBuf, usize)> = Vec::new();

    if let Some(p) = shell_folder(&hkcu, "Desktop") {
        list.push((p, 0));
    }
    if let Some(p) = shell_folder(&hklm, "Common Desktop") {
        list.push((p, 0));
    }
    if let Some(p) = shell_folder(&hkcu, "Start Menu") {
        list.push((p, 3));
    }
    if let Some(p) = shell_folder(&hklm, "Common Start Menu") {
        list.push((p, 3));
    }
    if let Some(roaming) = std::env::var_os("APPDATA").map(PathBuf::from) {
        let ql = roaming
            .join("Microsoft")
            .join("Internet Explorer")
            .join("Quick Launch");
        list.push((ql.clone(), 3));
        list.push((ql.join("User Pinned").join("TaskBar"), 1));
    }
    list
}

fn collect_lnk_files(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    let entries = match fs::read_dir(dir) {
        Ok(e) => e,
        Err(_) => return,
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let ft = match entry.file_type() {
            Ok(ft) => ft,
            Err(_) => continue,
        };
        if ft.is_dir() {
            if depth > 0 && !ft.is_symlink() {
                collect_lnk_files(&path, depth - 1, out);
            }
        } else if path
            .extension()
            .map(|e| e.to_string_lossy().eq_ignore_ascii_case("lnk"))
            .unwrap_or(false)
        {
            out.push(path);
        }
    }
}

fn reg_string(key: &winreg::RegKey, name: &str) -> Option<String> {
    use winreg::enums::{REG_EXPAND_SZ, REG_SZ};
    if let Ok(v) = key.get_value::<String, _>(name) {
        return Some(v.trim_end_matches('\0').to_string());
    }
    if let Ok(raw) = key.get_raw_value(name) {
        if raw.vtype == REG_SZ || raw.vtype == REG_EXPAND_SZ {
            let units: Vec<u16> = raw
                .bytes
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect();
            return Some(
                String::from_utf16_lossy(&units)
                    .trim_end_matches('\0')
                    .to_string(),
            );
        }
    }
    None
}

fn run_key_path() -> &'static str {
    "Software\\Microsoft\\Windows\\CurrentVersion\\Run"
}

fn read_run_value(name: &str) -> Option<String> {
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let key = hkcu.open_subkey(run_key_path()).ok()?;
    reg_string(&key, name)
}

fn write_run_value(name: &str, value: &str) -> Result<(), String> {
    use winreg::enums::{HKEY_CURRENT_USER, KEY_SET_VALUE};
    use winreg::RegKey;
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let key = hkcu
        .open_subkey_with_flags(run_key_path(), KEY_SET_VALUE)
        .map_err(|e| format!("打开启动项注册表失败: {e}"))?;
    key.set_value(name, &value.to_string())
        .map_err(|e| format!("写入启动项失败: {e}"))
}

fn split_command_line(raw: &str) -> (String, String) {
    let t = raw.trim_start();
    if let Some(rest) = t.strip_prefix('"') {
        if let Some(end) = rest.find('"') {
            let cmd = rest[..end].to_string();
            let args = rest[end + 1..].trim().to_string();
            return (cmd, args);
        }
    }
    match t.find(char::is_whitespace) {
        Some(i) => (t[..i].to_string(), t[i..].trim().to_string()),
        None => (t.to_string(), String::new()),
    }
}

pub fn get_targets(steam_root: &Path) -> Vec<LaunchTarget> {
    let exe = steam_root.join("steam.exe");
    let exe_norm = normalize_path(&exe);
    let mut targets: Vec<LaunchTarget> = Vec::new();
    let mut seen_dirs: HashSet<String> = HashSet::new();
    let mut seen_links: HashSet<String> = HashSet::new();

    for (dir, depth) in scan_dirs() {
        if !dir.is_dir() {
            continue;
        }
        let dir_key = dir.to_string_lossy().to_lowercase();
        if !seen_dirs.insert(dir_key) {
            continue;
        }
        let mut files = Vec::new();
        collect_lnk_files(&dir, depth, &mut files);
        for lnk in files {
            let key = lnk.to_string_lossy().to_lowercase();
            if !seen_links.insert(key) {
                continue;
            }
            if let Ok((target, args)) = read_lnk(&lnk) {
                if target.is_empty() {
                    continue;
                }
                if normalize_path(Path::new(&target)) == exe_norm {
                    let display = lnk.to_string_lossy().into_owned();
                    targets.push(LaunchTarget {
                        kind: "shortcut",
                        display: display.clone(),
                        target: display,
                        arguments: args,
                        run_name: String::new(),
                        command: String::new(),
                        raw: String::new(),
                    });
                }
            }
        }
    }

    if let Some(raw) = read_run_value("Steam") {
        let (cmd, arg_text) = split_command_line(&raw);
        if !cmd.is_empty() && normalize_path(Path::new(&cmd)) == exe_norm {
            targets.push(LaunchTarget {
                kind: "run",
                display: "开机启动项 HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run\\Steam"
                    .to_string(),
                target: "HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run\\Steam"
                    .to_string(),
                arguments: arg_text,
                run_name: "Steam".to_string(),
                command: cmd,
                raw,
            });
        }
    }

    targets
}

// ---------------------------------------------------------------------------
// 快捷方式/启动项快照与 -websocket 应用、还原
// ---------------------------------------------------------------------------

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "PascalCase")]
struct SnapshotFile {
    #[serde(default)]
    created: String,
    #[serde(default)]
    steam_root: String,
    #[serde(default)]
    shortcuts: Vec<ShortcutSnap>,
    #[serde(default)]
    run: Option<RunSnap>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "PascalCase")]
struct ShortcutSnap {
    #[serde(default)]
    path: String,
    #[serde(default)]
    arguments: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "PascalCase")]
struct RunSnap {
    #[serde(default)]
    name: String,
    #[serde(default)]
    raw: String,
}

fn snapshot_path() -> PathBuf {
    data_dir().join("shortcuts-snapshot.json")
}

fn load_snapshot() -> Option<SnapshotFile> {
    let text = fs::read_to_string(snapshot_path()).ok()?;
    serde_json::from_str::<SnapshotFile>(&text).ok()
}

fn run_raw_value(command: &str, args: &str) -> String {
    if args.is_empty() {
        format!("\"{command}\"")
    } else {
        format!("\"{command}\" {args}")
    }
}

pub fn update_websocket_config(steam_root: &Path) -> WsSummary {
    let targets = get_targets(steam_root);
    let mut summary = WsSummary {
        files: targets.len(),
        ..Default::default()
    };
    if targets.is_empty() {
        return summary;
    }

    let snap_path = snapshot_path();
    let backup_dir = data_dir().join("shortcut-backups");
    let mut snapshot = load_snapshot().unwrap_or_else(|| SnapshotFile {
        created: timestamp_iso(),
        steam_root: steam_root.to_string_lossy().into_owned(),
        shortcuts: Vec::new(),
        run: None,
    });

    for t in &targets {
        if has_websocket_arg(&t.arguments) {
            summary.already.push(t.display.clone());
            continue;
        }
        let new_args = add_websocket_arg(&t.arguments);
        let result: Result<(), String> = if t.kind == "shortcut" {
            if !snapshot
                .shortcuts
                .iter()
                .any(|s| s.path.eq_ignore_ascii_case(&t.target))
            {
                snapshot.shortcuts.push(ShortcutSnap {
                    path: t.target.clone(),
                    arguments: t.arguments.clone(),
                });
            }
            write_lnk_args(Path::new(&t.target), &new_args)
        } else {
            if snapshot.run.is_none() {
                snapshot.run = Some(RunSnap {
                    name: t.run_name.clone(),
                    raw: t.raw.clone(),
                });
            }
            write_run_value(&t.run_name, &run_raw_value(&t.command, &new_args))
        };

        match result {
            Ok(()) => summary.patched.push(t.display.clone()),
            Err(e) => summary.failed.push(format!("{} ({})", t.display, e)),
        }
    }

    if !summary.patched.is_empty() {
        let _ = fs::create_dir_all(&backup_dir);
        if snap_path.is_file() {
            let backup_path =
                backup_dir.join(format!("shortcuts-{}.json", timestamp_compact()));
            let _ = fs::copy(&snap_path, backup_path);
        }
        if let Ok(json) = serde_json::to_string_pretty(&snapshot) {
            let _ = fs::write(&snap_path, json);
        }
    }

    summary
}

pub fn restore_websocket_config(steam_root: &Path) -> RestoreSummary {
    let targets = get_targets(steam_root);
    let mut summary = RestoreSummary::default();
    if targets.is_empty() {
        return summary;
    }

    let snap_path = snapshot_path();
    let snapshot = load_snapshot();
    let mut done: HashSet<String> = HashSet::new();
    let done_ci = |done: &mut HashSet<String>, s: &str| {
        done.insert(s.to_lowercase());
    };

    if let Some(snap) = &snapshot {
        for s in &snap.shortcuts {
            if s.path.is_empty() {
                continue;
            }
            let target = targets
                .iter()
                .find(|t| t.kind == "shortcut" && t.target.eq_ignore_ascii_case(&s.path));
            let Some(t) = target else { continue };
            match write_lnk_args(Path::new(&t.target), &s.arguments) {
                Ok(()) => summary.restored.push(t.display.clone()),
                Err(e) => summary.failed.push(format!("{} ({})", t.display, e)),
            }
            done_ci(&mut done, &t.display);
        }
        if let Some(run) = &snap.run {
            if !run.raw.is_empty() {
                if let Some(t) = targets.iter().find(|t| t.kind == "run") {
                    match write_run_value(&run.name, &run.raw) {
                        Ok(()) => summary.restored.push(t.display.clone()),
                        Err(e) => summary.failed.push(format!("{} ({})", t.display, e)),
                    }
                    done_ci(&mut done, &t.display);
                }
            }
        }
    }

    // 没有快照或快照未覆盖时的兜底：直接移除 -websocket
    for t in &targets {
        if done.contains(&t.display.to_lowercase()) {
            continue;
        }
        if !regex_has_ws_only(&t.arguments) {
            continue;
        }
        let new_args = remove_websocket_arg(&t.arguments);
        let result: Result<(), String> = if t.kind == "shortcut" {
            write_lnk_args(Path::new(&t.target), &new_args)
        } else {
            write_run_value(&t.run_name, &run_raw_value(&t.command, &new_args))
        };
        match result {
            Ok(()) => summary.restored.push(t.display.clone()),
            Err(e) => summary.failed.push(format!("{} ({})", t.display, e)),
        }
    }

    if !summary.restored.is_empty() && summary.failed.is_empty() && snap_path.is_file() {
        let _ = fs::remove_file(&snap_path);
    }

    summary
}

/// 兜底还原只处理确实带 -websocket 的入口（与 PowerShell 版一致）。
fn regex_has_ws_only(args: &str) -> bool {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)(^|\s)-websocket(\s|$)").unwrap())
        .is_match(args)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn websocket_arg_roundtrip() {
        assert_eq!(add_websocket_arg(""), "-websocket");
        assert_eq!(add_websocket_arg("-console"), "-console -websocket");
        assert_eq!(add_websocket_arg("-websocket"), "-websocket");
        assert_eq!(remove_websocket_arg("-console -websocket"), "-console");
        assert_eq!(remove_websocket_arg("-websocket"), "");
        assert!(has_websocket_arg("-websocket -console"));
        assert!(!has_websocket_arg("-console"));
    }

    #[test]
    fn command_line_split() {
        assert_eq!(
            split_command_line("\"C:\\Program Files (x86)\\Steam\\steam.exe\" -silent"),
            (
                "C:\\Program Files (x86)\\Steam\\steam.exe".to_string(),
                "-silent".to_string()
            )
        );
        assert_eq!(
            split_command_line("C:\\Steam\\steam.exe -silent"),
            ("C:\\Steam\\steam.exe".to_string(), "-silent".to_string())
        );
        assert_eq!(
            split_command_line("\"C:\\Steam\\steam.exe\""),
            ("C:\\Steam\\steam.exe".to_string(), String::new())
        );
    }

    #[test]
    fn env_expand() {
        std::env::set_var("SLB_TEST_VAR", "abc");
        assert_eq!(expand_env_vars("%SLB_TEST_VAR%\\x"), "abc\\x");
        assert_eq!(expand_env_vars("plain"), "plain");
    }
}
