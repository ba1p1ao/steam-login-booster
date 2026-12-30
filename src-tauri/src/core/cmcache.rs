use regex::Regex;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use super::util::{data_dir, timestamp_compact, timestamp_iso};

/// Steam\config\config.vdf 中缓存的 CM 连接信息（诊断展示用）。
#[derive(Serialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct CmCacheInfo {
    /// `CM`（netfilter/UDP 节点列表）是否已被清空。
    pub cleared: bool,
    /// `CMWebSocket` 段是否已有 WebSocket 节点缓存（为空时不能清空 netfilter 列表）。
    pub has_websocket_cache: bool,
    pub cached_netfilter_count: usize,
}

/// 清空/还原 UDP CM 缓存的结果，随任务结果返回给前端。
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct CmCacheSummary {
    pub ok: bool,
    pub changed: bool,
    pub message: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "PascalCase")]
struct CmCacheSnapshot {
    #[serde(default)]
    config_path: String,
    #[serde(default)]
    original_cm: String,
    #[serde(default)]
    cleared_at: String,
    #[serde(default)]
    steam_root: String,
}

const SNAPSHOT_FILE: &str = "cm-cache-snapshot.json";

pub fn config_vdf_path(steam_root: &Path) -> PathBuf {
    steam_root.join("config").join("config.vdf")
}

fn snapshot_path() -> PathBuf {
    data_dir().join(SNAPSHOT_FILE)
}

fn cm_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#"(?m)^([ \t]*"CM"[ \t]+)"([^"]*)""#).unwrap())
}

fn ws_cache_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r#"(?i)"[a-z0-9.\-]+\.steamserver\.net:\d+""#).unwrap()
    })
}

/// 解析 config.vdf 中 `"CM"` 字段的值（`ip:port;ip:port;...`）。找不到返回 None。
pub fn parse_cm_value(text: &str) -> Option<String> {
    cm_regex()
        .captures(text)
        .and_then(|c| c.get(2))
        .map(|m| m.as_str().to_string())
}

/// 将 `"CM"` 字段的值替换为 `value`，保持其余内容与缩进不变。
pub fn set_cm_value(text: &str, value: &str) -> Option<String> {
    let re = cm_regex();
    if !re.is_match(text) {
        return None;
    }
    Some(
        re.replace(text, |caps: &regex::Captures| {
            format!("{}\"{}\"", &caps[1], value)
        })
        .into_owned(),
    )
}

pub fn count_cm_entries(cm: &str) -> usize {
    cm.split(';').filter(|s| !s.trim().is_empty()).count()
}

/// `CMWebSocket` 缓存段中是否至少有一个 `*.steamserver.net:port` 节点。
pub fn has_websocket_cache(text: &str) -> bool {
    let Some(i) = text.find("\"CMWebSocket\"") else {
        return false;
    };
    let tail = &text[i..];
    // 截取足够大的片段，避免后续内容误判（CMWebSocket 段通常远小于 200KB）。
    let seg = &tail[..tail.len().min(200_000)];
    ws_cache_regex().is_match(seg)
}

fn decode_vdf(bytes: &[u8]) -> (String, bool) {
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        (String::from_utf8_lossy(&bytes[3..]).into_owned(), true)
    } else {
        (String::from_utf8_lossy(bytes).into_owned(), false)
    }
}

fn write_vdf(path: &Path, text: &str, has_bom: bool) -> Result<(), String> {
    let mut out = Vec::with_capacity(text.len() + 3);
    if has_bom {
        out.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
    }
    out.extend_from_slice(text.as_bytes());
    fs::write(path, out).map_err(|e| format!("写入 config.vdf 失败: {e}"))
}

pub fn read_cm_cache(steam_root: &Path) -> CmCacheInfo {
    let text = match fs::read(config_vdf_path(steam_root)) {
        Ok(b) => decode_vdf(&b).0,
        Err(_) => return CmCacheInfo::default(),
    };
    let cm_value = parse_cm_value(&text);
    let cleared = cm_value.as_deref().map(|v| v.is_empty()).unwrap_or(false);
    CmCacheInfo {
        cleared,
        has_websocket_cache: has_websocket_cache(&text),
        cached_netfilter_count: cm_value.as_deref().map(count_cm_entries).unwrap_or(0),
    }
}

/// 清空 config.vdf 中缓存的 netfilter(UDP) CM 列表，并写入备份与还原快照。
///
/// 背景：Steam 在客户端内切换账号时不会沿用启动参数 `-websocket`，会重新按百分比在
/// UDP 与 WebSocket 之间掷骰子；一旦选中 UDP 且该线路登录失败，就要等约 30 秒超时才
/// 回退 WebSocket。清空 netfilter 列表后，Steam 在目录接口失败时（Fast-Fail 模式）
/// 会打印 `No NetFilter CMs, defaulting to WebSockets`，从而任何重连/切换账号都直接走
/// WebSocket。此函数要求 Steam 已退出（否则退出时可能用内存配置覆盖本修改）。
pub fn clear_cm_cache(steam_root: &Path) -> CmCacheSummary {
    let vdf = config_vdf_path(steam_root);
    if !vdf.is_file() {
        return CmCacheSummary {
            ok: false,
            changed: false,
            message: format!("未找到 config.vdf: {}", vdf.display()),
        };
    }
    let bytes = match fs::read(&vdf) {
        Ok(b) => b,
        Err(e) => {
            return CmCacheSummary {
                ok: false,
                changed: false,
                message: format!("读取 config.vdf 失败: {e}"),
            }
        }
    };
    let (text, has_bom) = decode_vdf(&bytes);
    let Some(cm) = parse_cm_value(&text) else {
        return CmCacheSummary {
            ok: false,
            changed: false,
            message: "config.vdf 中未找到 CM 缓存字段（Steam 版本可能不同），未调整 UDP CM 缓存。"
                .to_string(),
        };
    };
    if !has_websocket_cache(&text) {
        return CmCacheSummary {
            ok: false,
            changed: false,
            message: "Steam 尚未缓存 WebSocket CM 节点，跳过清空 UDP CM 缓存（请先用 -websocket 正常启动一次 Steam 再试）。"
                .to_string(),
        };
    }
    if cm.is_empty() {
        return CmCacheSummary {
            ok: true,
            changed: false,
            message: "UDP CM 缓存已经是空的，切换账号/重连会直接走 WebSocket。".to_string(),
        };
    }

    let entry_count = count_cm_entries(&cm);
    let backup_dir = data_dir().join("steam-config-backups");
    let _ = fs::create_dir_all(&backup_dir);
    let backup = backup_dir.join(format!("config.vdf-{}.bak", timestamp_compact()));
    if let Err(e) = fs::copy(&vdf, &backup) {
        return CmCacheSummary {
            ok: false,
            changed: false,
            message: format!("备份 config.vdf 失败: {e}"),
        };
    }

    let Some(new_text) = set_cm_value(&text, "") else {
        return CmCacheSummary {
            ok: false,
            changed: false,
            message: "修改 config.vdf 失败。".to_string(),
        };
    };
    if let Err(e) = write_vdf(&vdf, &new_text, has_bom) {
        return CmCacheSummary {
            ok: false,
            changed: false,
            message: e,
        };
    }

    let snapshot = CmCacheSnapshot {
        config_path: vdf.to_string_lossy().into_owned(),
        original_cm: cm,
        cleared_at: timestamp_iso(),
        steam_root: steam_root.to_string_lossy().into_owned(),
    };
    if let Ok(json) = serde_json::to_string_pretty(&snapshot) {
        let _ = fs::write(snapshot_path(), json);
    }

    CmCacheSummary {
        ok: true,
        changed: true,
        message: format!(
            "已清空 Steam 缓存的 UDP CM 列表（原 {entry_count} 个节点，备份: {}）。之后重连/切换账号将直接走 WebSocket，不再等 30 秒 UDP 超时。",
            backup.display()
        ),
    }
}

/// 撤销清空操作：把快照里的原始 netfilter 列表写回 config.vdf（仅当当前为空时）。
pub fn restore_cm_cache() -> CmCacheSummary {
    let snap_path = snapshot_path();
    let snapshot = fs::read_to_string(&snap_path)
        .ok()
        .and_then(|t| serde_json::from_str::<CmCacheSnapshot>(&t).ok());
    let Some(snapshot) = snapshot else {
        return CmCacheSummary {
            ok: true,
            changed: false,
            message: "没有 UDP CM 缓存清空记录，无需还原。".to_string(),
        };
    };

    let vdf = PathBuf::from(&snapshot.config_path);
    if vdf.is_file() && !snapshot.original_cm.is_empty() {
        if let Ok(bytes) = fs::read(&vdf) {
            let (text, has_bom) = decode_vdf(&bytes);
            if let Some(current) = parse_cm_value(&text) {
                if current.is_empty() {
                    if let Some(new_text) = set_cm_value(&text, &snapshot.original_cm) {
                        let _ = write_vdf(&vdf, &new_text, has_bom);
                    }
                }
            }
        }
    }
    let _ = fs::remove_file(&snap_path);

    CmCacheSummary {
        ok: true,
        changed: true,
        message: "已还原 Steam 的 UDP CM 缓存（netfilter 列表）。".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "\"InstallConfigStore\"\n{\n\t\"Software\"\n\t{\n\t\t\"Valve\"\n\t\t{\n\t\t\t\"Steam\"\n\t\t\t{\n\t\t\t\t\"CM\"\t\t\"1.2.3.4:27017;5.6.7.8:27018\"\n\t\t\t\t\"PercentDefaultWebSockets\"\t\t\"50\"\n\t\t\t\t\"CMWebSocket\"\n\t\t\t\t{\n\t\t\t\t\t\"cmp2-hkg1.steamserver.net:443\"\n\t\t\t\t\t{\n\t\t\t\t\t\t\"dc\"\t\t\"hkg1\"\n\t\t\t\t\t}\n\t\t\t\t}\n\t\t\t}\n\t\t}\n\t}\n}\n";

    #[test]
    fn parse_and_set_cm() {
        assert_eq!(
            parse_cm_value(SAMPLE).as_deref(),
            Some("1.2.3.4:27017;5.6.7.8:27018")
        );
        let cleared = set_cm_value(SAMPLE, "").unwrap();
        assert_eq!(parse_cm_value(&cleared).as_deref(), Some(""));
        assert!(cleared.contains("\"CM\"\t\t\"\""));
        let restored = set_cm_value(&cleared, "1.2.3.4:27017").unwrap();
        assert_eq!(parse_cm_value(&restored).as_deref(), Some("1.2.3.4:27017"));
        assert!(restored.contains("\"PercentDefaultWebSockets\"\t\t\"50\""));
    }

    #[test]
    fn websocket_cache_detection() {
        assert!(has_websocket_cache(SAMPLE));
        let no_ws = SAMPLE.replace("cmp2-hkg1.steamserver.net:443", "some-other-key");
        assert!(!has_websocket_cache(&no_ws));
        assert!(!has_websocket_cache("\"InstallConfigStore\" { }"));
    }

    #[test]
    fn count_entries() {
        assert_eq!(count_cm_entries("1.2.3.4:27017;5.6.7.8:27018;"), 2);
        assert_eq!(count_cm_entries(""), 0);
    }
}
