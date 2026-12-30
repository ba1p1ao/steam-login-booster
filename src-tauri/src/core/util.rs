use chrono::Local;
use std::path::PathBuf;
use std::process::Command;

pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// 本地数据目录：%LOCALAPPDATA%\SteamLoginBooster（日志、快照、hosts 备份）。
pub fn data_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let dir = base.join("SteamLoginBooster");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

pub fn logs_dir() -> PathBuf {
    let dir = data_dir().join("logs");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

/// 追加一行运行日志到 %LOCALAPPDATA%\SteamLoginBooster\logs\SteamLoginBooster-yyyyMMdd.log
pub fn log_line(level: &str, msg: &str) {
    use std::io::Write;
    let file = logs_dir().join(format!(
        "SteamLoginBooster-{}.log",
        Local::now().format("%Y%m%d")
    ));
    let line = format!(
        "{} [{}] {}\n",
        Local::now().format("%Y-%m-%d %H:%M:%S"),
        level,
        msg
    );
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&file)
    {
        let _ = f.write_all(line.as_bytes());
    }
}

/// 读取文本文件，非法 UTF-8 字节用替代符替换后返回。
/// Steam 的日志（如 console_log.txt）可能混入 GBK 编码的中文错误信息，
/// 直接 read_to_string 会整文件失败，所以读取 Steam 日志必须走这个函数。
pub fn read_text_lossy(path: &std::path::Path) -> Option<String> {
    std::fs::read(path)
        .ok()
        .map(|b| String::from_utf8_lossy(&b).into_owned())
}

pub fn timestamp_compact() -> String {
    Local::now().format("%Y%m%d-%H%M%S-%3f").to_string()
}

pub fn timestamp_iso() -> String {
    Local::now().format("%Y-%m-%dT%H:%M:%S").to_string()
}

/// 隐藏控制台窗口执行命令（ipconfig 等）。
pub fn hidden(cmd: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
}

pub fn is_admin() -> bool {
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::{CloseHandle, HANDLE};
        use windows::Win32::Security::{
            GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
        };
        use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
        unsafe {
            let mut token = HANDLE::default();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
                return false;
            }
            let mut elevation = TOKEN_ELEVATION::default();
            let mut len = 0u32;
            let ok = GetTokenInformation(
                token,
                TokenElevation,
                Some(&mut elevation as *mut _ as *mut _),
                std::mem::size_of::<TOKEN_ELEVATION>() as u32,
                &mut len,
            )
            .is_ok();
            let _ = CloseHandle(token);
            ok && elevation.TokenIsElevated != 0
        }
    }
    #[cfg(not(windows))]
    {
        false
    }
}

pub fn open_folder(path: &std::path::Path) {
    let _ = Command::new("explorer.exe")
        .arg(path.as_os_str())
        .spawn();
}
