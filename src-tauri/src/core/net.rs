use regex::Regex;
use serde::Serialize;
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream, ToSocketAddrs, UdpSocket};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

const API_HOST: &str = "api.steampowered.com";
const API_PATH: &str = "/ISteamDirectory/GetCMListForConnect/v1/?cellid=0&qoslevel=3";

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ProbeResult {
    pub ip: String,
    pub ok: bool,
    pub ms: u64,
    pub error: String,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ProbeOutcome {
    pub candidates: Vec<ProbeResult>,
    pub stable: Vec<ProbeResult>,
    pub selected: Vec<String>,
    /// "fixed" | "failfast"
    pub recommended: String,
    pub message: String,
    pub existing_ips: Vec<String>,
}

fn ipv4_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^\d{1,3}(?:\.\d{1,3}){3}$").unwrap())
}

pub fn is_valid_ipv4(s: &str) -> bool {
    ipv4_regex().is_match(s) && s.parse::<Ipv4Addr>().is_ok()
}

fn dedup_push(list: &mut Vec<String>, ip: &str) {
    if is_valid_ipv4(ip) && !list.iter().any(|x| x == ip) {
        list.push(ip.to_string());
    }
}

/// 收集 api.steampowered.com 的候选 IP：手动指定 + 系统 DNS + 指定 DNS 服务器 + DoH。
pub fn collect_candidates(extra: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();

    for x in extra {
        dedup_push(&mut out, x.trim());
    }

    // 系统 DNS（会读取 hosts，已写入 hosts 后查到的可能是旧值/127.0.0.1）
    if let Ok(addrs) = (API_HOST, 443u16).to_socket_addrs() {
        for a in addrs {
            if let IpAddr::V4(v4) = a.ip() {
                dedup_push(&mut out, &v4.to_string());
            }
        }
    }

    // 直接向公共 DNS 发 UDP 查询，绕过 hosts 与本地缓存
    for server in ["223.5.5.5", "119.29.29.29"] {
        for ip in dns_query_a(API_HOST, server, Duration::from_secs(3)) {
            dedup_push(&mut out, &ip);
        }
    }

    // DoH（JSON API）
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(4))
        .build();
    let doh: [(&str, Option<(&str, &str)>); 3] = [
        (
            "https://dns.alidns.com/resolve?name=api.steampowered.com&type=A",
            None,
        ),
        (
            "https://cloudflare-dns.com/dns-query?name=api.steampowered.com&type=A",
            Some(("accept", "application/dns-json")),
        ),
        (
            "https://dns.google/resolve?name=api.steampowered.com&type=A",
            None,
        ),
    ];
    for (url, header) in doh {
        let mut req = agent.get(url);
        if let Some((k, v)) = header {
            req = req.set(k, v);
        }
        if let Ok(resp) = req.call() {
            if let Ok(body) = resp.into_string() {
                if let Ok(json) = serde_json::from_str::<serde_json::Value>(&body) {
                    if let Some(arr) = json.get("Answer").and_then(|a| a.as_array()) {
                        for ans in arr {
                            let typ = ans.get("type").and_then(|t| t.as_u64()).unwrap_or(0);
                            if typ == 1 {
                                if let Some(data) = ans.get("data").and_then(|d| d.as_str()) {
                                    dedup_push(&mut out, data);
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    out
}

// ---------------------------------------------------------------------------
// 最小 DNS A 记录查询（UDP，避免引入额外依赖）
// ---------------------------------------------------------------------------

pub fn dns_query_a(name: &str, server: &str, timeout: Duration) -> Vec<String> {
    let sock = match UdpSocket::bind("0.0.0.0:0") {
        Ok(s) => s,
        Err(_) => return Vec::new(),
    };
    let _ = sock.set_read_timeout(Some(timeout));
    let _ = sock.set_write_timeout(Some(timeout));
    if sock.connect((server, 53)).is_err() {
        return Vec::new();
    }

    let mut q: Vec<u8> = vec![0x51, 0x4c, 0x01, 0x00, 0x00, 0x01, 0, 0, 0, 0, 0, 0];
    for label in name.split('.') {
        if label.is_empty() || label.len() > 63 {
            return Vec::new();
        }
        q.push(label.len() as u8);
        q.extend_from_slice(label.as_bytes());
    }
    q.push(0);
    q.extend_from_slice(&[0x00, 0x01, 0x00, 0x01]);

    if sock.send(&q).is_err() {
        return Vec::new();
    }
    let mut buf = [0u8; 1024];
    let n = match sock.recv(&mut buf) {
        Ok(n) => n,
        Err(_) => return Vec::new(),
    };
    parse_dns_a(&buf[..n])
}

fn skip_dns_name(buf: &[u8], mut pos: usize) -> Option<usize> {
    let mut guard = 0;
    while pos < buf.len() {
        guard += 1;
        if guard > 128 {
            return None;
        }
        let len = buf[pos];
        if len == 0 {
            return Some(pos + 1);
        }
        if len & 0xC0 == 0xC0 {
            return Some(pos + 2);
        }
        pos += 1 + len as usize;
    }
    None
}

fn parse_dns_a(buf: &[u8]) -> Vec<String> {
    let mut ips = Vec::new();
    if buf.len() < 12 {
        return ips;
    }
    let qd = u16::from_be_bytes([buf[4], buf[5]]) as usize;
    let an = u16::from_be_bytes([buf[6], buf[7]]) as usize;
    let mut pos = 12usize;
    for _ in 0..qd {
        pos = match skip_dns_name(buf, pos) {
            Some(p) => p,
            None => return ips,
        };
        pos += 4;
        if pos > buf.len() {
            return ips;
        }
    }
    for _ in 0..an {
        pos = match skip_dns_name(buf, pos) {
            Some(p) => p,
            None => break,
        };
        if pos + 10 > buf.len() {
            break;
        }
        let rtype = u16::from_be_bytes([buf[pos], buf[pos + 1]]);
        let rdlen = u16::from_be_bytes([buf[pos + 8], buf[pos + 9]]) as usize;
        pos += 10;
        if pos + rdlen > buf.len() {
            break;
        }
        if rtype == 1 && rdlen == 4 {
            let ip = Ipv4Addr::new(buf[pos], buf[pos + 1], buf[pos + 2], buf[pos + 3]);
            ips.push(ip.to_string());
        }
        pos += rdlen;
    }
    ips
}

// ---------------------------------------------------------------------------
// 单个候选 IP 的可用性测试：TCP 443 → TLS(SNI=api.steampowered.com) → 实际接口
// ---------------------------------------------------------------------------

#[allow(deprecated)]
fn tls_config() -> Arc<rustls::ClientConfig> {
    static CFG: OnceLock<Arc<rustls::ClientConfig>> = OnceLock::new();
    CFG.get_or_init(|| {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let mut roots = rustls::RootCertStore::empty();
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        Arc::new(
            rustls::ClientConfig::builder()
                .with_root_certificates(roots)
                .with_no_client_auth(),
        )
    })
    .clone()
}

fn fail(ip: &str, ms: u64, error: impl Into<String>) -> ProbeResult {
    ProbeResult {
        ip: ip.to_string(),
        ok: false,
        ms,
        error: error.into(),
    }
}

pub fn test_api_ip(ip: &str, timeout_ms: u64) -> ProbeResult {
    let parsed: Ipv4Addr = match ip.parse() {
        Ok(v) => v,
        Err(_) => return fail(ip, 0, "无效的 IP 地址"),
    };
    let timeout = Duration::from_millis(timeout_ms.max(500));
    let addr = SocketAddr::new(IpAddr::V4(parsed), 443);
    let start = Instant::now();

    let stream = match TcpStream::connect_timeout(&addr, timeout) {
        Ok(s) => s,
        Err(e) => {
            let msg = if e.kind() == std::io::ErrorKind::TimedOut
                || e.to_string().to_lowercase().contains("timed out")
            {
                "TCP 连接超时".to_string()
            } else {
                format!("TCP 连接失败: {e}")
            };
            return fail(ip, start.elapsed().as_millis() as u64, msg);
        }
    };
    let _ = stream.set_read_timeout(Some(timeout));
    let _ = stream.set_write_timeout(Some(timeout));

    use rustls::pki_types::ServerName;
    let server_name = match ServerName::try_from(API_HOST.to_string()) {
        Ok(n) => n,
        Err(e) => return fail(ip, start.elapsed().as_millis() as u64, format!("SNI 无效: {e}")),
    };
    let conn = match rustls::ClientConnection::new(tls_config(), server_name) {
        Ok(c) => c,
        Err(e) => return fail(ip, start.elapsed().as_millis() as u64, format!("TLS 初始化失败: {e}")),
    };
    let mut tls = rustls::StreamOwned::new(conn, stream);

    let req = format!(
        "GET {API_PATH} HTTP/1.1\r\nHost: {API_HOST}\r\nUser-Agent: SteamLoginBooster/{}\r\nAccept: application/json\r\nConnection: close\r\n\r\n",
        crate::VERSION
    );
    if let Err(e) = tls.write_all(req.as_bytes()).and_then(|_| tls.flush()) {
        return fail(ip, start.elapsed().as_millis() as u64, format!("TLS 握手/发送失败: {e}"));
    }

    let mut body: Vec<u8> = Vec::new();
    let mut limited = (&mut tls).take(256 * 1024);
    if let Err(e) = limited.read_to_end(&mut body) {
        if body.is_empty() {
            return fail(ip, start.elapsed().as_millis() as u64, format!("读取响应失败: {e}"));
        }
    }
    let ms = start.elapsed().as_millis() as u64;
    let text = String::from_utf8_lossy(&body);
    let status_ok = text.starts_with("HTTP/1.1 200") || text.starts_with("HTTP/1.0 200");
    let has_serverlist = text.contains("serverlist");
    if status_ok && has_serverlist {
        ProbeResult {
            ip: ip.to_string(),
            ok: true,
            ms,
            error: String::new(),
        }
    } else if !status_ok {
        let status_line = text.lines().next().unwrap_or("").trim().to_string();
        fail(ip, ms, format!("HTTP 响应异常: {status_line}"))
    } else {
        fail(ip, ms, "返回内容不是有效的 CM 列表")
    }
}

/// 并行测试一组 IP（每个 IP 独立超时），返回与输入同序的结果。
pub fn test_ips(ips: &[String], timeout_ms: u64) -> Vec<ProbeResult> {
    let results: Vec<std::sync::Mutex<Option<ProbeResult>>> =
        (0..ips.len()).map(|_| std::sync::Mutex::new(None)).collect();
    std::thread::scope(|scope| {
        for (i, ip) in ips.iter().enumerate() {
            let slot = &results[i];
            scope.spawn(move || {
                let r = test_api_ip(ip, timeout_ms);
                if let Ok(mut g) = slot.lock() {
                    *g = Some(r);
                }
            });
        }
    });
    results
        .into_iter()
        .filter_map(|m| m.into_inner().ok().flatten())
        .collect()
}

/// 完整探测流程：收集候选 → 初测 → 稳定性复测 → 排序选优。
/// `existing_ips` 为 hosts 中已有且仍稳定的 IP，会优先保留。
pub fn probe(extra: &[String], existing_ips: &[String], top: usize, timeout_ms: u64) -> ProbeOutcome {
    let candidates = collect_candidates(extra);
    if candidates.is_empty() {
        return ProbeOutcome {
            candidates: Vec::new(),
            stable: Vec::new(),
            selected: Vec::new(),
            recommended: "failfast".to_string(),
            message: "未能获得任何候选 IP（系统 DNS、公共 DNS 与 DoH 均无结果）。".to_string(),
            existing_ips: existing_ips.to_vec(),
        };
    }

    let mut first = test_ips(&candidates, timeout_ms);
    first.sort_by(|a, b| b.ok.cmp(&a.ok).then(a.ms.cmp(&b.ms)));

    let pass1: Vec<&ProbeResult> = first.iter().filter(|r| r.ok).collect();
    if pass1.is_empty() {
        return ProbeOutcome {
            candidates: first,
            stable: Vec::new(),
            selected: Vec::new(),
            recommended: "failfast".to_string(),
            message: "所有候选 IP 均不可用：当前网络可能对 Steam API 有整体阻断，hosts 方案无法解决。可改用应急 Fast-Fail 模式。".to_string(),
            existing_ips: existing_ips.to_vec(),
        };
    }

    // 复测：通过初测的前 probeCount 个 + hosts 中已有的
    let probe_count = (top * 3).max(6);
    let mut pool: Vec<String> = pass1.iter().take(probe_count).map(|r| r.ip.clone()).collect();
    for r in &pass1 {
        if existing_ips.iter().any(|x| x == &r.ip) && !pool.contains(&r.ip) {
            pool.push(r.ip.clone());
        }
    }

    let second = test_ips(&pool, timeout_ms);
    let mut stable: Vec<ProbeResult> = Vec::new();
    for (ip, sec) in pool.iter().zip(second.iter()) {
        if sec.ok {
            if let Some(f) = pass1.iter().find(|r| &r.ip == ip) {
                stable.push(ProbeResult {
                    ip: ip.clone(),
                    ok: true,
                    ms: (f.ms + sec.ms) / 2,
                    error: String::new(),
                });
            }
        }
    }

    if stable.is_empty() {
        return ProbeOutcome {
            candidates: first,
            stable,
            selected: Vec::new(),
            recommended: "failfast".to_string(),
            message: "候选 IP 复测均不稳定，本次不建议写入 hosts。可稍后重试或使用应急 Fast-Fail。".to_string(),
            existing_ips: existing_ips.to_vec(),
        };
    }

    // 优先保留当前 hosts 中仍然稳定的 IP
    let mut stable_existing: Vec<&ProbeResult> = stable
        .iter()
        .filter(|r| existing_ips.iter().any(|x| x == &r.ip))
        .collect();
    let mut stable_others: Vec<&ProbeResult> = stable
        .iter()
        .filter(|r| !existing_ips.iter().any(|x| x == &r.ip))
        .collect();
    stable_existing.sort_by_key(|r| r.ms);
    stable_others.sort_by_key(|r| r.ms);
    let mut selected: Vec<String> = Vec::new();
    for r in stable_existing.into_iter().chain(stable_others.into_iter()) {
        if selected.len() >= top {
            break;
        }
        selected.push(r.ip.clone());
    }

    let message = format!("探测完成，推荐使用固定 IP 模式（{}）。", selected.join(", "));
    ProbeOutcome {
        candidates: first,
        stable,
        selected,
        recommended: "fixed".to_string(),
        message,
        existing_ips: existing_ips.to_vec(),
    }
}

/// 通过系统解析器查询 api.steampowered.com 当前解析结果（用于展示与 Fast-Fail 验证）。
pub fn resolve_api_ips() -> Vec<String> {
    let mut out = Vec::new();
    if let Ok(addrs) = (API_HOST, 443u16).to_socket_addrs() {
        for a in addrs {
            if let IpAddr::V4(v4) = a.ip() {
                let s = v4.to_string();
                if !out.contains(&s) {
                    out.push(s);
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ipv4_validation() {
        assert!(is_valid_ipv4("1.2.3.4"));
        assert!(is_valid_ipv4("255.255.255.255"));
        assert!(!is_valid_ipv4("999.1.1.1"));
        assert!(!is_valid_ipv4("api.steampowered.com"));
        assert!(!is_valid_ipv4("1.2.3"));
    }

    #[test]
    fn parse_dns_response() {
        // 构造一个伪造响应：1 个 question，2 个 answer（A 记录 + CNAME）
        let mut buf: Vec<u8> = vec![0x51, 0x4c, 0x81, 0x80, 0, 1, 0, 2, 0, 0, 0, 0];
        // question: api.steampowered.com A IN
        for label in API_HOST.split('.') {
            buf.push(label.len() as u8);
            buf.extend_from_slice(label.as_bytes());
        }
        buf.extend_from_slice(&[0, 0, 1, 0, 1]);
        // answer 1: CNAME -> test.example.com
        buf.extend_from_slice(&[0xC0, 0x0C, 0, 5, 0, 1, 0, 0, 0, 60, 0, 2, 0xC0, 0x0C]);
        // answer 2: pointer -> 1.2.3.4
        buf.extend_from_slice(&[0xC0, 0x0C, 0, 1, 0, 1, 0, 0, 0, 60, 0, 4, 1, 2, 3, 4]);
        let ips = parse_dns_a(&buf);
        assert_eq!(ips, vec!["1.2.3.4".to_string()]);
    }
}
