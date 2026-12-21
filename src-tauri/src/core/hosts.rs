use regex::Regex;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use super::util::{data_dir, hidden, timestamp_compact};

pub const MARKER_BEGIN: &str =
    "# >>> SteamLoginBooster BEGIN (auto-generated; run -Restore to remove)";
pub const MARKER_END: &str = "# <<< SteamLoginBooster END";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TextEncoding {
    Utf8,
    Utf8Bom,
    Utf16Le,
    Utf16Be,
}

pub fn system_hosts_path() -> PathBuf {
    let root = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    root.join("System32").join("drivers").join("etc").join("hosts")
}

/// 按原文件 BOM 解码 hosts 文本。
pub fn decode(bytes: &[u8]) -> (String, TextEncoding) {
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        (
            String::from_utf8_lossy(&bytes[3..]).into_owned(),
            TextEncoding::Utf8Bom,
        )
    } else if bytes.starts_with(&[0xFF, 0xFE]) {
        (
            decode_utf16(&bytes[2..], true),
            TextEncoding::Utf16Le,
        )
    } else if bytes.starts_with(&[0xFE, 0xFF]) {
        (
            decode_utf16(&bytes[2..], false),
            TextEncoding::Utf16Be,
        )
    } else {
        (String::from_utf8_lossy(bytes).into_owned(), TextEncoding::Utf8)
    }
}

fn decode_utf16(bytes: &[u8], little: bool) -> String {
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|c| {
            if little {
                u16::from_le_bytes([c[0], c[1]])
            } else {
                u16::from_be_bytes([c[0], c[1]])
            }
        })
        .collect();
    String::from_utf16_lossy(&units)
}

/// 按原文件编码写回 hosts 文本（保留 BOM 形式）。
pub fn encode(text: &str, encoding: TextEncoding) -> Vec<u8> {
    match encoding {
        TextEncoding::Utf8 => text.as_bytes().to_vec(),
        TextEncoding::Utf8Bom => {
            let mut out = vec![0xEF, 0xBB, 0xBF];
            out.extend_from_slice(text.as_bytes());
            out
        }
        TextEncoding::Utf16Le => {
            let mut out = vec![0xFF, 0xFE];
            for u in text.encode_utf16() {
                out.extend_from_slice(&u.to_le_bytes());
            }
            out
        }
        TextEncoding::Utf16Be => {
            let mut out = vec![0xFE, 0xFF];
            for u in text.encode_utf16() {
                out.extend_from_slice(&u.to_be_bytes());
            }
            out
        }
    }
}

fn line_core(line: &str) -> &str {
    line.trim_start_matches([' ', '\t'])
        .trim_end_matches(['\r', '\n'])
        .trim_end_matches([' ', '\t'])
}

/// 移除 hosts 中由本工具写入的标记区块（含区块结束行的换行）。
pub fn strip_block(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut in_block = false;
    for line in text.split_inclusive('\n') {
        let core = line_core(line);
        if !in_block {
            if core.starts_with("# >>> SteamLoginBooster BEGIN") {
                in_block = true;
                continue;
            }
            out.push_str(line);
        } else if core.starts_with("# <<< SteamLoginBooster END") {
            in_block = false;
        }
    }
    out
}

/// 在 clean 文本后追加（或替换为）新的标记区块。
pub fn set_block(text: &str, ips: &[String]) -> String {
    let mut out = strip_block(text);
    if !out.is_empty() && !out.ends_with("\r\n") {
        out.push_str("\r\n");
    }
    out.push_str(MARKER_BEGIN);
    out.push_str("\r\n");
    for ip in ips {
        out.push_str(ip);
        out.push_str(" api.steampowered.com\r\n");
    }
    out.push_str(MARKER_END);
    out.push_str("\r\n");
    out
}

/// 解析标记区块中已有的 api.steampowered.com 映射 IP。
pub fn block_ips(text: &str) -> Vec<String> {
    let mut ips = Vec::new();
    let mut in_block = false;
    for line in text.split('\n') {
        let core = line_core(line);
        if !in_block {
            if core.starts_with("# >>> SteamLoginBooster BEGIN") {
                in_block = true;
            }
            continue;
        }
        if core.starts_with("# <<< SteamLoginBooster END") {
            break;
        }
        static RE: OnceLock<Regex> = OnceLock::new();
        let re = RE.get_or_init(|| {
            Regex::new(r"^\s*(\d{1,3}(?:\.\d{1,3}){3})\s+api\.steampowered\.com\b").unwrap()
        });
        if let Some(c) = re.captures(core) {
            if let Some(m) = c.get(1) {
                ips.push(m.as_str().to_string());
            }
        }
    }
    ips
}

/// 读取 hosts 当前状态：("none" | "fixed" | "failfast", ips)。
pub fn read_hosts_state(path: &Path) -> (String, Vec<String>) {
    let bytes = match fs::read(path) {
        Ok(b) => b,
        Err(_) => return ("none".to_string(), Vec::new()),
    };
    let (text, _) = decode(&bytes);
    let ips = block_ips(&text);
    if ips.is_empty() {
        ("none".to_string(), ips)
    } else if ips.iter().any(|ip| ip == "127.0.0.1") {
        ("failfast".to_string(), ips)
    } else {
        ("fixed".to_string(), ips)
    }
}

pub fn backup_hosts(path: &Path) -> Result<PathBuf, String> {
    let dir = data_dir().join("backups");
    fs::create_dir_all(&dir).map_err(|e| format!("创建备份目录失败: {e}"))?;
    let dest = dir.join(format!("hosts-{}.bak", timestamp_compact()));
    fs::copy(path, &dest).map_err(|e| format!("备份 hosts 失败: {e}"))?;
    Ok(dest)
}

pub fn write_hosts(path: &Path, text: &str, encoding: TextEncoding) -> Result<(), String> {
    fs::write(path, encode(text, encoding)).map_err(|e| format!("写入 hosts 失败: {e}"))
}

pub fn flush_dns() {
    let mut cmd = Command::new("ipconfig");
    cmd.arg("/flushdns");
    hidden(&mut cmd);
    let _ = cmd.output();
}

/// 测试用：校验 ipv4 文本。
pub fn is_ipv4(s: &str) -> bool {
    s.parse::<std::net::Ipv4Addr>().is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "127.0.0.1 localhost\r\n# keep me\r\n";

    #[test]
    fn set_and_strip_block() {
        let text = set_block(SAMPLE, &["1.2.3.4".into(), "5.6.7.8".into()]);
        assert!(text.starts_with(SAMPLE));
        assert!(text.contains(MARKER_BEGIN));
        assert!(text.contains("1.2.3.4 api.steampowered.com\r\n"));
        assert_eq!(block_ips(&text), vec!["1.2.3.4".to_string(), "5.6.7.8".to_string()]);

        // 重复写入不会产生重复区块
        let again = set_block(&text, &["9.9.9.9".into()]);
        assert_eq!(again.matches(MARKER_BEGIN).count(), 1);
        assert_eq!(block_ips(&again), vec!["9.9.9.9".to_string()]);

        // 移除区块后恢复原内容
        let stripped = strip_block(&text);
        assert_eq!(stripped.replace("\r\n", "\n"), SAMPLE.replace("\r\n", "\n"));
    }

    #[test]
    fn strip_block_keeps_other_lines() {
        let raw = "a\r\n# >>> SteamLoginBooster BEGIN (auto-generated; run -Restore to remove)\r\n127.0.0.1 api.steampowered.com\r\n# <<< SteamLoginBooster END\r\nb\r\n";
        assert_eq!(strip_block(raw), "a\r\nb\r\n");
        assert_eq!(block_ips(raw), vec!["127.0.0.1".to_string()]);
    }

    #[test]
    fn decode_encode_roundtrip() {
        let text = "# >>> SteamLoginBooster BEGIN (auto-generated; run -Restore to remove)\r\n1.2.3.4 api.steampowered.com\r\n# <<< SteamLoginBooster END\r\n";
        for enc in [
            TextEncoding::Utf8,
            TextEncoding::Utf8Bom,
            TextEncoding::Utf16Le,
            TextEncoding::Utf16Be,
        ] {
            let bytes = encode(text, enc);
            let (decoded, detected) = decode(&bytes);
            assert_eq!(detected, enc);
            assert_eq!(decoded, text);
        }
    }
}
