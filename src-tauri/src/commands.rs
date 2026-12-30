use crate::core::diagnose;
use crate::core::hosts;
use crate::core::net;
use crate::core::steam;
use crate::core::util;
use crate::elevated::{self, ElevatedTask, TaskResult};

fn new_task_id() -> String {
    format!(
        "{}-{}",
        chrono::Local::now().format("%Y%m%d%H%M%S%3f"),
        std::process::id()
    )
}

#[tauri::command]
pub async fn get_snapshot() -> Result<diagnose::Snapshot, String> {
    tauri::async_runtime::spawn_blocking(diagnose::build_snapshot)
        .await
        .map_err(|e| format!("读取状态失败: {e}"))
}

#[tauri::command]
pub async fn probe_api(
    extra_ips: Vec<String>,
    timeout_ms: Option<u64>,
) -> Result<net::ProbeOutcome, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let (_, existing) = hosts::read_hosts_state(&hosts::system_hosts_path());
        let timeout = timeout_ms.unwrap_or(4000).clamp(1000, 15000);
        let outcome = net::probe(&extra_ips, &existing, 3, timeout);
        util::log_line(
            "INFO",
            &format!(
                "API 探测: 候选 {} 个, 稳定 {} 个, 推荐 {}",
                outcome.candidates.len(),
                outcome.stable.len(),
                outcome.recommended
            ),
        );
        outcome
    })
    .await
    .map_err(|e| format!("探测失败: {e}"))
}

#[tauri::command]
pub async fn apply_fixed(ips: Vec<String>, patch_websocket: bool) -> Result<TaskResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let steam_root = steam::find_steam_path().map(|p| p.to_string_lossy().into_owned());
        let task = ElevatedTask {
            id: new_task_id(),
            kind: "applyFixed".to_string(),
            ips,
            patch_websocket,
            steam_root,
            timeout_ms: 4000,
        };
        elevated::run_task(task)
    })
    .await
    .map_err(|e| format!("执行失败: {e}"))?
}

/// Fast-Fail / 恢复默认都会读写 Steam 的 config.vdf（清空或还原 UDP CM 缓存），
/// 需要 Steam 处于退出状态，否则修改可能被 Steam 退出时的内存配置覆盖。
fn prepare_steam_closed() -> Result<Option<String>, String> {
    let root = steam::find_steam_path();
    if let Some(r) = &root {
        if steam::is_steam_running() {
            util::log_line(
                "STEP",
                "检测到 Steam 正在运行，先关闭 Steam 以安全更新 config.vdf 缓存...",
            );
            steam::shutdown_steam(r)?;
            util::log_line("OK", "Steam 已关闭");
        }
    }
    Ok(root.map(|p| p.to_string_lossy().into_owned()))
}

#[tauri::command]
pub async fn apply_fastfail(patch_websocket: bool) -> Result<TaskResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let steam_root = prepare_steam_closed()?;
        let task = ElevatedTask {
            id: new_task_id(),
            kind: "applyFailFast".to_string(),
            ips: Vec::new(),
            patch_websocket,
            steam_root,
            timeout_ms: 4000,
        };
        elevated::run_task(task)
    })
    .await
    .map_err(|e| format!("执行失败: {e}"))?
}

#[tauri::command]
pub async fn restore_default() -> Result<TaskResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let steam_root = prepare_steam_closed()?;
        let task = ElevatedTask {
            id: new_task_id(),
            kind: "restore".to_string(),
            ips: Vec::new(),
            patch_websocket: false,
            steam_root,
            timeout_ms: 4000,
        };
        elevated::run_task(task)
    })
    .await
    .map_err(|e| format!("执行失败: {e}"))?
}

#[tauri::command]
pub async fn restart_steam(websocket: bool) -> Result<Option<f64>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let root = steam::find_steam_path().ok_or_else(|| "未找到 Steam 安装目录".to_string())?;
        util::log_line(
            "STEP",
            &format!("重启 Steam 并测量启动耗时（websocket={websocket}）"),
        );
        let r = steam::restart_steam_and_measure(&root, websocket);
        match &r {
            Ok(Some(v)) => util::log_line("OK", &format!("本次 Steam 启动耗时: {v:.2} 秒")),
            Ok(None) => util::log_line(
                "WARN",
                "未在 240 秒内检测到启动完成（可能需要手动登录），登录后重新检测即可查看记录。",
            ),
            Err(e) => util::log_line("ERROR", e),
        }
        r
    })
    .await
    .map_err(|e| format!("重启 Steam 失败: {e}"))?
}

#[tauri::command]
pub async fn open_data_dir() -> Result<(), String> {
    util::open_folder(&util::data_dir());
    Ok(())
}
