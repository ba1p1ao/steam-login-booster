use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::core::cmcache;
use crate::core::hosts;
use crate::core::launch;
use crate::core::net;
use crate::core::steam;
use crate::core::util;

/// 提权子任务：由非管理员主进程写入任务文件，再通过 UAC 拉起自身执行。
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ElevatedTask {
    pub id: String,
    /// "applyFixed" | "applyFailFast" | "restore"
    pub kind: String,
    #[serde(default)]
    pub ips: Vec<String>,
    #[serde(default)]
    pub patch_websocket: bool,
    #[serde(default)]
    pub steam_root: Option<String>,
    #[serde(default)]
    pub timeout_ms: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct TaskResult {
    pub ok: bool,
    pub message: String,
    pub ips: Vec<String>,
    pub hosts_backup: Option<String>,
    pub ws: Option<launch::WsSummary>,
    pub cm_cache: Option<cmcache::CmCacheSummary>,
    pub restored: Vec<String>,
    pub failed: Vec<String>,
}

impl TaskResult {
    fn fail(msg: impl Into<String>) -> Self {
        TaskResult {
            ok: false,
            message: msg.into(),
            ..Default::default()
        }
    }
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn tasks_dir() -> PathBuf {
    let dir = util::data_dir().join("tasks");
    let _ = fs::create_dir_all(&dir);
    dir
}

fn result_path_for(task_path: &Path) -> PathBuf {
    task_path.with_extension("result.json")
}

// ---------------------------------------------------------------------------
// 提权子进程入口
// ---------------------------------------------------------------------------

/// 子进程模式：读取任务文件、执行、写回结果文件，返回进程退出码。
pub fn run_task_file(task_file: &str) -> i32 {
    let task_path = PathBuf::from(task_file);
    let result_path = result_path_for(&task_path);

    let outcome = std::panic::catch_unwind(|| -> TaskResult {
        let text = match fs::read_to_string(&task_path) {
            Ok(t) => t,
            Err(e) => return TaskResult::fail(format!("读取任务文件失败: {e}")),
        };
        let task: ElevatedTask = match serde_json::from_str(&text) {
            Ok(t) => t,
            Err(e) => return TaskResult::fail(format!("解析任务文件失败: {e}")),
        };
        execute_task(&task)
    })
    .unwrap_or_else(|_| TaskResult::fail("执行提权任务时发生内部错误"));

    if let Ok(json) = serde_json::to_string(&outcome) {
        let _ = fs::write(&result_path, json);
    }
    0
}

// ---------------------------------------------------------------------------
// 主进程：发起提权任务并等待结果
// ---------------------------------------------------------------------------

pub fn run_task(task: ElevatedTask) -> Result<TaskResult, String> {
    util::log_line("STEP", &format!("任务 {} 开始 ({})", task.id, task.kind));
    let result = if util::is_admin() {
        util::log_line("INFO", "当前进程已是管理员，直接执行任务");
        execute_task(&task)
    } else {
        spawn_elevated_and_wait(&task)?
    };
    util::log_line(
        if result.ok { "OK" } else { "ERROR" },
        &format!("任务 {} 结束: {}", task.id, result.message),
    );
    Ok(result)
}

fn spawn_elevated_and_wait(task: &ElevatedTask) -> Result<TaskResult, String> {
    let dir = tasks_dir();
    let task_path = dir.join(format!("task-{}.json", task.id));
    let result_path = result_path_for(&task_path);
    let _ = fs::remove_file(&result_path);

    let task_json = serde_json::to_string(task).map_err(|e| format!("序列化任务失败: {e}"))?;
    fs::write(&task_path, task_json).map_err(|e| format!("写入任务文件失败: {e}"))?;

    let exe = std::env::current_exe().map_err(|e| format!("获取程序路径失败: {e}"))?;
    let params = format!("--elevated \"{}\"", task_path.display());

    let ret = {
        use windows::core::PCWSTR;
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::Shell::ShellExecuteW;
        use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;

        let verb = to_wide("runas");
        let file = to_wide(&exe.to_string_lossy());
        let params_w = to_wide(&params);
        unsafe {
            ShellExecuteW(
                HWND::default(),
                PCWSTR(verb.as_ptr()),
                PCWSTR(file.as_ptr()),
                PCWSTR(params_w.as_ptr()),
                PCWSTR::null(),
                SW_HIDE,
            )
        }
    };

    let code = ret.0 as isize;
    if code <= 32 {
        let _ = fs::remove_file(&task_path);
        let reason = match code {
            2 | 3 => "找不到程序文件",
            5 => "已取消管理员授权，或提权被系统拒绝",
            26 => "共享冲突",
            27 | 31 => "文件关联不完整",
            32 => "找不到所需的 DLL",
            _ => "请求管理员权限失败",
        };
        util::log_line("WARN", &format!("ShellExecuteW(runas) 返回 {code}: {reason}"));
        return Err(format!("{reason}（ShellExecute 返回 {code}）"));
    }

    let deadline = Instant::now() + Duration::from_secs(180);
    loop {
        if result_path.is_file() {
            if let Ok(text) = fs::read_to_string(&result_path) {
                if let Ok(res) = serde_json::from_str::<TaskResult>(&text) {
                    let _ = fs::remove_file(&task_path);
                    let _ = fs::remove_file(&result_path);
                    return Ok(res);
                }
            }
        }
        if Instant::now() > deadline {
            return Err(
                "等待管理员操作完成超时（180 秒）。提权窗口可能被安全软件拦截，可重试。".to_string(),
            );
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

// ---------------------------------------------------------------------------
// 实际任务执行（提权上下文中运行）
// ---------------------------------------------------------------------------

fn execute_task(task: &ElevatedTask) -> TaskResult {
    match task.kind.as_str() {
        "applyFixed" => apply_fixed(task),
        "applyFailFast" => apply_failfast(task),
        "restore" => restore(task),
        other => TaskResult::fail(format!("未知任务类型: {other}")),
    }
}

fn patch_ws_if_needed(task: &ElevatedTask) -> Option<launch::WsSummary> {
    if !task.patch_websocket {
        return None;
    }
    let root = task
        .steam_root
        .clone()
        .map(PathBuf::from)
        .or_else(steam::find_steam_path)?;
    if !root.join("steam.exe").is_file() {
        return None;
    }
    Some(launch::update_websocket_config(&root))
}

fn apply_fixed(task: &ElevatedTask) -> TaskResult {
    let mut ips: Vec<String> = Vec::new();
    for ip in &task.ips {
        let ip = ip.trim();
        if hosts::is_ipv4(ip) && !ips.iter().any(|x| x == ip) {
            ips.push(ip.to_string());
        }
    }
    if ips.is_empty() {
        return TaskResult::fail("没有可写入的有效 IP 地址。");
    }

    let hosts_path = hosts::system_hosts_path();
    if !hosts_path.is_file() {
        return TaskResult::fail(format!("hosts 文件不存在: {}", hosts_path.display()));
    }

    let backup = match hosts::backup_hosts(&hosts_path) {
        Ok(p) => p,
        Err(e) => return TaskResult::fail(e),
    };
    let (text, encoding) = match fs::read(&hosts_path) {
        Ok(bytes) => hosts::decode(&bytes),
        Err(e) => return TaskResult::fail(format!("读取 hosts 失败: {e}")),
    };

    let new_text = hosts::set_block(&text, &ips);
    if let Err(e) = hosts::write_hosts(&hosts_path, &new_text, encoding) {
        return TaskResult::fail(e);
    }
    hosts::flush_dns();
    std::thread::sleep(Duration::from_millis(300));

    let timeout = task.timeout_ms.max(3000);
    let mut verified: Vec<String> = Vec::new();
    for ip in &ips {
        let r = net::test_api_ip(ip, timeout);
        if r.ok {
            verified.push(ip.clone());
            util::log_line("OK", &format!("写入后验证 {ip}: OK ({} ms)", r.ms));
        } else {
            util::log_line(
                "WARN",
                &format!("写入后验证 {ip}: 失败 ({})", r.error),
            );
        }
    }

    if verified.is_empty() {
        let _ = fs::copy(&backup, &hosts_path);
        hosts::flush_dns();
        return TaskResult {
            ok: false,
            message: "所有已写入 IP 在验证时均失败，已回滚到修改前的 hosts。当前网络可能整体阻断，建议改用应急 Fast-Fail 模式。".to_string(),
            ips: Vec::new(),
            hosts_backup: Some(backup.to_string_lossy().into_owned()),
            ..Default::default()
        };
    }

    if verified.len() < ips.len() {
        let adjusted = hosts::set_block(&text, &verified);
        let _ = hosts::write_hosts(&hosts_path, &adjusted, encoding);
        hosts::flush_dns();
        util::log_line(
            "WARN",
            &format!("部分 IP 写入后失效，已保留: {}", verified.join(", ")),
        );
    }

    let ws = patch_ws_if_needed(task);
    TaskResult {
        ok: true,
        message: format!(
            "hosts 已更新并通过验证（{}）。重启 Steam 后生效。",
            verified.join(", ")
        ),
        ips: verified,
        hosts_backup: Some(backup.to_string_lossy().into_owned()),
        ws,
        ..Default::default()
    }
}

fn apply_failfast(task: &ElevatedTask) -> TaskResult {
    let hosts_path = hosts::system_hosts_path();
    if !hosts_path.is_file() {
        return TaskResult::fail(format!("hosts 文件不存在: {}", hosts_path.display()));
    }
    let backup = match hosts::backup_hosts(&hosts_path) {
        Ok(p) => p,
        Err(e) => return TaskResult::fail(e),
    };
    let (text, encoding) = match fs::read(&hosts_path) {
        Ok(bytes) => hosts::decode(&bytes),
        Err(e) => return TaskResult::fail(format!("读取 hosts 失败: {e}")),
    };
    let new_text = hosts::set_block(&text, &["127.0.0.1".to_string()]);
    if let Err(e) = hosts::write_hosts(&hosts_path, &new_text, encoding) {
        return TaskResult::fail(e);
    }
    hosts::flush_dns();

    let mut applied = false;
    for _ in 0..12 {
        std::thread::sleep(Duration::from_millis(250));
        if net::resolve_api_ips().iter().any(|ip| ip == "127.0.0.1") {
            applied = true;
            break;
        }
    }
    if !applied {
        let _ = fs::copy(&backup, &hosts_path);
        hosts::flush_dns();
        return TaskResult {
            ok: false,
            message: "快速失败规则未生效，已回滚到修改前的 hosts。".to_string(),
            ips: Vec::new(),
            hosts_backup: Some(backup.to_string_lossy().into_owned()),
            ..Default::default()
        };
    }

    let ws = patch_ws_if_needed(task);
    let steam_root = task
        .steam_root
        .clone()
        .map(PathBuf::from)
        .or_else(steam::find_steam_path);
    let cm_cache = match &steam_root {
        Some(root) => cmcache::clear_cm_cache(root),
        None => cmcache::CmCacheSummary {
            ok: false,
            changed: false,
            message: "未找到 Steam 安装目录，未调整 UDP CM 缓存。".to_string(),
        },
    };
    let mut message = "已启用应急快速失败：api.steampowered.com -> 127.0.0.1。重启 Steam 后生效；依赖该域名的部分在线功能可能受影响。".to_string();
    if cm_cache.changed {
        message.push_str(" 已清空缓存的 UDP CM 列表，之后重连/切换账号将直接走 WebSocket。");
    } else if !cm_cache.ok {
        message.push(' ');
        message.push_str(&cm_cache.message);
    }
    TaskResult {
        ok: true,
        message,
        ips: vec!["127.0.0.1".to_string()],
        hosts_backup: Some(backup.to_string_lossy().into_owned()),
        ws,
        cm_cache: Some(cm_cache),
        ..Default::default()
    }
}

fn restore(task: &ElevatedTask) -> TaskResult {
    let hosts_path = hosts::system_hosts_path();
    if !hosts_path.is_file() {
        return TaskResult::fail(format!("hosts 文件不存在: {}", hosts_path.display()));
    }
    let backup = match hosts::backup_hosts(&hosts_path) {
        Ok(p) => p,
        Err(e) => return TaskResult::fail(e),
    };
    let (text, encoding) = match fs::read(&hosts_path) {
        Ok(bytes) => hosts::decode(&bytes),
        Err(e) => return TaskResult::fail(format!("读取 hosts 失败: {e}")),
    };
    let cleaned = hosts::strip_block(&text);
    if let Err(e) = hosts::write_hosts(&hosts_path, &cleaned, encoding) {
        return TaskResult::fail(e);
    }
    hosts::flush_dns();

    let root = task
        .steam_root
        .clone()
        .map(PathBuf::from)
        .or_else(steam::find_steam_path);
    let mut restored = Vec::new();
    let mut failed = Vec::new();
    if let Some(root) = root {
        let summary = launch::restore_websocket_config(&root);
        restored = summary.restored;
        failed = summary.failed;
    }

    let cm_cache = cmcache::restore_cm_cache();
    let mut message = "已移除 hosts 中的 SteamLoginBooster 规则，并还原 Steam 启动参数（如有）；重启 Steam 后生效。".to_string();
    if cm_cache.changed {
        message.push(' ');
        message.push_str(&cm_cache.message);
    }

    TaskResult {
        ok: true,
        message,
        ips: Vec::new(),
        hosts_backup: Some(backup.to_string_lossy().into_owned()),
        ws: None,
        cm_cache: Some(cm_cache),
        restored,
        failed,
    }
}
