use chrono::{Duration, Local, NaiveDateTime};
use regex::Regex;
use serde::Serialize;
use std::path::Path;
use std::sync::OnceLock;

use super::cmcache;
use super::hosts;
use super::launch::{self, TargetInfo};
use super::net;
use super::steam;
use super::util;

#[derive(Serialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct StartupStats {
    pub exists: bool,
    pub values: Vec<f64>,
    pub median: f64,
    pub max: f64,
    pub slow: usize,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct CmEvent {
    pub time: String,
    pub seconds: i64,
    pub failed: bool,
}

#[derive(Serialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct CmStats {
    pub total: usize,
    pub failed: usize,
    pub fail_avg: f64,
    pub max: i64,
    pub events: Vec<CmEvent>,
}

#[derive(Serialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct ConnStats {
    pub udp_chosen: usize,
    pub ws_chosen: usize,
    pub udp_timeouts: usize,
    pub ws_timeouts: usize,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub version: String,
    pub is_admin: bool,
    pub steam_root: Option<String>,
    pub steam_running: bool,
    /// "none" | "fixed" | "failfast"
    pub hosts_mode: String,
    pub hosts_ips: Vec<String>,
    pub targets: Vec<TargetInfo>,
    pub ws_ready: usize,
    pub api_resolution: Vec<String>,
    pub chooser: Option<i32>,
    pub startup: StartupStats,
    pub cm: CmStats,
    pub conn: ConnStats,
    /// config.vdf 中缓存的 UDP/netfilter CM 列表是否已清空（清空后重连/切换账号直接走 WebSocket）。
    pub cm_cache_cleared: bool,
    pub data_dir: String,
    pub log_file: String,
}

/// 解析日志行首的时间戳 `[2026-12-30 10:58:54]`。
pub fn parse_log_timestamp(line: &str) -> Option<NaiveDateTime> {
    if line.starts_with('[') && line.len() >= 21 {
        return NaiveDateTime::parse_from_str(&line[1..20], "%Y-%m-%d %H:%M:%S").ok();
    }
    None
}

pub fn parse_startup_time(line: &str) -> Option<f64> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(r"System startup time: ([\d.]+) seconds").expect("valid regex")
    });
    re.captures(line)?.get(1)?.as_str().parse::<f64>().ok()
}

pub fn startup_stats(steam_root: &Path) -> StartupStats {
    let log = steam_root.join("logs").join("console_log.txt");
    let text = match util::read_text_lossy(&log) {
        Some(t) => t,
        None => return StartupStats::default(),
    };
    let all: Vec<f64> = text.lines().filter_map(parse_startup_time).collect();
    if all.is_empty() {
        return StartupStats::default();
    }
    let last: Vec<f64> = all.iter().rev().take(12).rev().cloned().collect();

    let mut sorted = last.clone();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let n = sorted.len();
    let median = if n % 2 == 1 {
        sorted[n / 2]
    } else {
        (sorted[n / 2 - 1] + sorted[n / 2]) / 2.0
    };
    let max = sorted.last().cloned().unwrap_or(0.0);
    let slow = last.iter().filter(|v| **v >= 30.0).count();

    StartupStats {
        exists: true,
        values: last,
        median: round2(median),
        max: round2(max),
        slow,
    }
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

fn round1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

pub fn cm_stats(steam_root: &Path) -> CmStats {
    let log = steam_root.join("logs").join("connection_log.txt");
    let text = match util::read_text_lossy(&log) {
        Some(t) => t,
        None => return CmStats::default(),
    };

    static RE_START: OnceLock<Regex> = OnceLock::new();
    static RE_END: OnceLock<Regex> = OnceLock::new();
    let re_start = RE_START.get_or_init(|| {
        Regex::new(r"^\[(\d{4}-\d{2}-\d{2} \d{2}:\d{2}:\d{2})\] CCMInterface::YieldingConnect")
            .unwrap()
    });
    let re_end = RE_END.get_or_init(|| {
        Regex::new(r"^\[(\d{4}-\d{2}-\d{2} \d{2}:\d{2}:\d{2})\] GetCMListForConnect -- (.*)$")
            .unwrap()
    });

    let lines: Vec<&str> = text.lines().collect();
    let mut events: Vec<(NaiveDateTime, String, i64, bool)> = Vec::new();

    for i in 0..lines.len() {
        let Some(cs) = re_start.captures(lines[i]) else {
            continue;
        };
        let start_text = cs.get(1).map(|m| m.as_str()).unwrap_or("");
        let start_dt = NaiveDateTime::parse_from_str(start_text, "%Y-%m-%d %H:%M:%S").ok();
        let end = (i + 1..(i + 8).min(lines.len())).find_map(|j| re_end.captures(lines[j]));
        if let Some(ce) = end {
            let end_text = ce.get(1).map(|m| m.as_str()).unwrap_or("");
            let message = ce.get(2).map(|m| m.as_str()).unwrap_or("");
            let seconds = match (
                start_dt,
                NaiveDateTime::parse_from_str(end_text, "%Y-%m-%d %H:%M:%S").ok(),
            ) {
                (Some(a), Some(b)) => (b - a).num_seconds(),
                _ => 0,
            };
            let when = start_dt.unwrap_or_else(|| Local::now().naive_local());
            events.push((
                when,
                start_text.to_string(),
                seconds,
                message.to_lowercase().contains("failed"),
            ));
        }
    }

    if events.is_empty() {
        return CmStats::default();
    }

    let cutoff = Local::now().naive_local() - Duration::days(30);
    let mut recent: Vec<&(NaiveDateTime, String, i64, bool)> =
        events.iter().filter(|e| e.0 >= cutoff).collect();
    if recent.is_empty() {
        recent = events.iter().collect();
    }

    let failed: Vec<&&(NaiveDateTime, String, i64, bool)> =
        recent.iter().filter(|e| e.3).collect();
    let fail_avg = if failed.is_empty() {
        0.0
    } else {
        round1(failed.iter().map(|e| e.2 as f64).sum::<f64>() / failed.len() as f64)
    };
    let max = recent.iter().map(|e| e.2).max().unwrap_or(0);

    let start = recent.len().saturating_sub(20);
    let ev: Vec<CmEvent> = recent[start..]
        .iter()
        .map(|e| CmEvent {
            time: e.1.clone(),
            seconds: e.2,
            failed: e.3,
        })
        .collect();

    CmStats {
        total: recent.len(),
        failed: failed.len(),
        fail_avg,
        max,
        events: ev,
    }
}

pub fn conn_stats(steam_root: &Path) -> ConnStats {
    let log = steam_root.join("logs").join("connection_log.txt");
    let text = match util::read_text_lossy(&log) {
        Some(t) => t,
        None => return ConnStats::default(),
    };
    let cutoff = (Local::now() - Duration::days(30))
        .format("%Y-%m-%d")
        .to_string();
    let mut stats = ConnStats::default();

    for line in text.lines() {
        if line.len() < 12 || !line.starts_with('[') {
            continue;
        }
        if &line[1..11] < cutoff.as_str() {
            continue;
        }
        if line.contains("using UDP as default") {
            stats.udp_chosen += 1;
        } else if line.contains("using WebSockets as default") {
            stats.ws_chosen += 1;
        } else if line.contains("ConnectionDisconnected('I/O Operation Failed')") {
            if line.contains("UDP)") {
                stats.udp_timeouts += 1;
            } else if line.contains("WebSocket)") {
                stats.ws_timeouts += 1;
            }
        }
    }
    stats
}

pub fn build_snapshot() -> Snapshot {
    let steam_root = steam::find_steam_path();
    let steam_running = steam::is_steam_running();
    let hosts_path = hosts::system_hosts_path();
    let (hosts_mode, hosts_ips) = hosts::read_hosts_state(&hosts_path);

    let mut targets: Vec<TargetInfo> = Vec::new();
    let mut ws_ready = 0usize;
    let mut startup = StartupStats::default();
    let mut cm = CmStats::default();
    let mut conn = ConnStats::default();
    let mut chooser = None;
    let mut cm_cache_cleared = false;

    if let Some(root) = &steam_root {
        let t = launch::get_targets(root);
        ws_ready = t.iter().filter(|x| x.info().has_websocket).count();
        targets = t.iter().map(|x| x.info()).collect();
        startup = startup_stats(root);
        cm = cm_stats(root);
        conn = conn_stats(root);
        chooser = steam::read_user_chooser(root);
        cm_cache_cleared = cmcache::read_cm_cache(root).cleared;
    }

    Snapshot {
        version: crate::VERSION.to_string(),
        is_admin: util::is_admin(),
        steam_root: steam_root.map(|p| p.to_string_lossy().into_owned()),
        steam_running,
        hosts_mode,
        hosts_ips,
        targets,
        ws_ready,
        api_resolution: net::resolve_api_ips(),
        chooser,
        startup,
        cm,
        conn,
        cm_cache_cleared,
        data_dir: util::data_dir().to_string_lossy().into_owned(),
        log_file: util::logs_dir()
            .join(format!(
                "SteamLoginBooster-{}.log",
                Local::now().format("%Y%m%d")
            ))
            .to_string_lossy()
            .into_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_startup() {
        assert_eq!(
            parse_startup_time("[2026-12-21 21:35:02] System startup time: 3.37 seconds"),
            Some(3.37)
        );
        assert_eq!(parse_startup_time("no match here"), None);
    }

    #[test]
    fn parse_line_timestamp() {
        let ts = parse_log_timestamp("[2026-12-30 10:58:54] System startup time: 3.09 seconds").unwrap();
        assert_eq!(ts.format("%H:%M:%S").to_string(), "10:58:54");
        assert!(parse_log_timestamp("System startup time: 3.09 seconds").is_none());
    }

    #[test]
    fn lossy_read_handles_non_utf8_log() {
        // 模拟 Steam 日志中混入 GBK 字节的情况：read_to_string 会失败，lossy 读取仍可拿到关键行
        let tmp = std::env::temp_dir().join("slb_lossy_console_test.txt");
        let mut bytes: Vec<u8> = Vec::new();
        bytes.extend_from_slice("[2026-12-30 10:58:54] Error: AppError_46 with \"".as_bytes());
        bytes.extend_from_slice(&[0xB2, 0xD9, 0xD7, 0xF7]); // GBK “操作”
        bytes.extend_from_slice("\"\r\n[2026-12-30 10:58:54] System startup time: 3.09 seconds\r\n".as_bytes());
        std::fs::write(&tmp, &bytes).unwrap();
        assert!(std::fs::read_to_string(&tmp).is_err());
        let text = util::read_text_lossy(&tmp).unwrap();
        let hit = text.lines().find_map(parse_startup_time);
        assert_eq!(hit, Some(3.09));
        let _ = std::fs::remove_file(&tmp);
    }
}
