use regex::Regex;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use super::util::{self, hidden};

/// 通过注册表与常见安装目录定位 Steam。
pub fn find_steam_path() -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();

    #[cfg(windows)]
    {
        use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
        use winreg::RegKey;

        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        if let Ok(k) = hkcu.open_subkey("Software\\Valve\\Steam") {
            if let Ok(v) = k.get_value::<String, _>("SteamPath") {
                candidates.push(PathBuf::from(v));
            }
        }
        let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
        for sub in ["SOFTWARE\\WOW6432Node\\Valve\\Steam", "SOFTWARE\\Valve\\Steam"] {
            if let Ok(k) = hklm.open_subkey(sub) {
                if let Ok(v) = k.get_value::<String, _>("InstallPath") {
                    candidates.push(PathBuf::from(v));
                }
            }
        }
    }

    candidates.push(PathBuf::from(r"C:\Program Files (x86)\Steam"));
    candidates.push(PathBuf::from(r"C:\Program Files\Steam"));

    candidates
        .into_iter()
        .find(|p| !p.as_os_str().is_empty() && p.join("steam.exe").is_file())
}

pub fn is_steam_running() -> bool {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::Foundation::CloseHandle;
        use windows::Win32::System::Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
            TH32CS_SNAPPROCESS,
        };
        let snap = match CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) {
            Ok(h) => h,
            Err(_) => return false,
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut found = false;
        if Process32FirstW(snap, &mut entry).is_ok() {
            loop {
                let name = String::from_utf16_lossy(&entry.szExeFile);
                if name.trim_end_matches('\0').eq_ignore_ascii_case("steam.exe") {
                    found = true;
                    break;
                }
                if Process32NextW(snap, &mut entry).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snap);
        found
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// 读取 config.vdf 中的 AlwaysShowUserChooser。None 表示未找到该字段。
pub fn read_user_chooser(steam_root: &Path) -> Option<i32> {
    let p = steam_root.join("config").join("config.vdf");
    let bytes = std::fs::read(&p).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(r#"(?i)"AlwaysShowUserChooser"\s+"(-?\d+)""#).expect("valid regex")
    });
    let caps = re.captures(&text)?;
    caps.get(1)?.as_str().parse::<i32>().ok()
}

/// 若 Steam 正在运行，以 `steam.exe -shutdown` 正常关闭并等待其退出（最多 90 秒）。
/// 修改 `config.vdf` 等文件前必须先关闭 Steam，否则退出时可能被内存中的配置覆盖。
pub fn shutdown_steam(steam_root: &Path) -> Result<(), String> {
    if !is_steam_running() {
        return Ok(());
    }
    let exe = steam_root.join("steam.exe");
    if !exe.is_file() {
        return Err(format!("未找到 steam.exe: {}", exe.display()));
    }
    let mut cmd = Command::new(&exe);
    cmd.arg("-shutdown");
    hidden(&mut cmd);
    let _ = cmd.status();

    let deadline = Instant::now() + Duration::from_secs(90);
    while Instant::now() < deadline {
        if !is_steam_running() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    Err("Steam 未能自动关闭，请先手动完全退出 Steam 后再试。".to_string())
}

/// 关闭 Steam（如正在运行），以 -websocket 重启并测量启动耗时（秒）。
/// 返回 Ok(None) 表示 240 秒内没有在 console_log.txt 中等到启动完成记录。
pub fn restart_steam_and_measure(steam_root: &Path, websocket: bool) -> Result<Option<f64>, String> {
    let exe = steam_root.join("steam.exe");
    if !exe.is_file() {
        return Err(format!("未找到 steam.exe: {}", exe.display()));
    }
    let console = steam_root.join("logs").join("console_log.txt");

    if is_steam_running() {
        let mut shutdown = Command::new(&exe);
        shutdown.arg("-shutdown");
        hidden(&mut shutdown);
        let _ = shutdown.status();

        let deadline = Instant::now() + Duration::from_secs(90);
        while Instant::now() < deadline {
            if !is_steam_running() {
                break;
            }
            std::thread::sleep(Duration::from_millis(500));
        }
    }
    std::thread::sleep(Duration::from_secs(2));

    // 注意：console_log.txt 可能混有 GBK 字节，不能用 read_to_string。
    let before = util::read_text_lossy(&console)
        .map(|s| s.lines().count())
        .unwrap_or(0);

    let mut cmd = Command::new(&exe);
    if websocket {
        cmd.arg("-websocket");
    }
    cmd.spawn()
        .map_err(|e| format!("启动 Steam 失败: {e}"))?;
    let spawn_at = chrono::Local::now().naive_local();

    let deadline = Instant::now() + Duration::from_secs(240);
    while Instant::now() < deadline {
        std::thread::sleep(Duration::from_secs(1));
        if let Some(text) = util::read_text_lossy(&console) {
            let lines: Vec<&str> = text.lines().collect();
            if lines.len() > before {
                for line in lines.iter().skip(before) {
                    if let Some(v) = super::diagnose::parse_startup_time(line) {
                        return Ok(Some(v));
                    }
                }
            } else if lines.len() < before {
                // 日志被轮转 / 重建（行数变少）：只接受本次启动时间之后的记录。
                for line in &lines {
                    if let Some(ts) = super::diagnose::parse_log_timestamp(line) {
                        if ts + chrono::Duration::seconds(5) < spawn_at {
                            continue;
                        }
                        if let Some(v) = super::diagnose::parse_startup_time(line) {
                            return Ok(Some(v));
                        }
                    }
                }
            }
        }
    }
    Ok(None)
}
