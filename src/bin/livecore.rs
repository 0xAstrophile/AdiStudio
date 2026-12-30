//! AdiStudio LIVE core engine helper (1.0.51).
//!
//! Adi asked for a stream path like the "Install TikTok LIVE
//! core engine if needed" component in another studio's
//! installer. That component is ByteDance's proprietary
//! MediaSDK; AdiStudio is clean-room and never bundles or
//! downloads it. This helper is AdiStudio's own native core
//! engine component instead: installed by the Setup component
//! of the same name (and shipped in the portable zip), it owns
//! the pre-LIVE push-endpoint probe so a dead/unreachable RTMP
//! host is reported before Go LIVE instead of hanging the
//! publish. Room creation, heartbeat, RTMP publish verdict and
//! the virtual camera stay in AdiStudio itself; if this helper
//! is not installed, the previous in-app probe still runs and
//! every existing LIVE method keeps working unchanged.
//!
//! Protocol (stdout, key=value lines, never any stream key):
//!   engine=adistudio-livecore
//!   version=<crate version>
//!   protocol=1
//!   push_host=<host or empty>
//!   push_reachable=true|false|unknown
//!   latency_ms=<n or empty>

use std::io::Write;
use std::net::{TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

/// Split `rtmp://host[:port]/...` / `rtmps://...` into
/// (host, port). Anything after the first '/' (app name, and
/// any key a user pasted into the URL) is dropped here and
/// never echoed back.
fn parse_push_endpoint(url: &str) -> Option<(String, u16)> {
    let url = url.trim();
    let (rest, default_port) = if let Some(r) = url.strip_prefix("rtmps://") {
        (r, 443u16)
    } else if let Some(r) = url.strip_prefix("rtmp://") {
        (r, 1935u16)
    } else {
        return None;
    };
    let authority = rest.split('/').next().unwrap_or("");
    // Strip any userinfo; it is never part of a push endpoint.
    let authority = authority.rsplit('@').next().unwrap_or("");
    if authority.is_empty() {
        return None;
    }
    if let Some(stripped) = authority.strip_prefix('[') {
        // [ipv6]:port
        let (host, tail) = stripped.split_once(']')?;
        let port = tail
            .strip_prefix(':')
            .and_then(|p| p.parse::<u16>().ok())
            .unwrap_or(default_port);
        if host.is_empty() {
            return None;
        }
        return Some((host.to_string(), port));
    }
    match authority.rsplit_once(':') {
        Some((host, port)) if !host.is_empty() => {
            Some((host.to_string(), port.parse::<u16>().ok()?))
        }
        _ => Some((authority.to_string(), default_port)),
    }
}

fn probe(host: &str, port: u16) -> (bool, Option<u128>) {
    let started = Instant::now();
    let addrs = match (host, port).to_socket_addrs() {
        Ok(a) => a,
        Err(_) => return (false, None),
    };
    for addr in addrs {
        if TcpStream::connect_timeout(&addr, Duration::from_millis(1200)).is_ok() {
            return (true, Some(started.elapsed().as_millis()));
        }
    }
    (false, None)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut out = String::new();
    out.push_str("engine=adistudio-livecore\n");
    out.push_str(&format!("version={}\n", env!("CARGO_PKG_VERSION")));
    out.push_str("protocol=1\n");
    // --self-test [endpoint]: endpoint is scheme://host[:port]
    // only (AdiStudio sanitizes before calling); parse again
    // here so a full URL can never leak a key into the report.
    let endpoint = args
        .iter()
        .position(|a| a == "--self-test")
        .and_then(|i| args.get(i + 1));
    match endpoint.and_then(|e| parse_push_endpoint(e)) {
        Some((host, port)) => {
            let (reachable, latency) = probe(&host, port);
            out.push_str(&format!("push_host={host}\n"));
            out.push_str(&format!("push_reachable={reachable}\n"));
            out.push_str(&format!(
                "latency_ms={}\n",
                latency.map(|n| n.to_string()).unwrap_or_default()
            ));
        }
        None => {
            out.push_str("push_host=\n");
            out.push_str("push_reachable=unknown\n");
            out.push_str("latency_ms=\n");
        }
    }
    let _ = std::io::stdout().write_all(out.as_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoint_parse_drops_path_and_key() {
        assert_eq!(
            parse_push_endpoint("rtmp://push-rtmp-l1-sg01.tiktokcdn.com/stage/SECRETKEY"),
            Some(("push-rtmp-l1-sg01.tiktokcdn.com".into(), 1935))
        );
        assert_eq!(
            parse_push_endpoint("rtmps://example.com/live"),
            Some(("example.com".into(), 443))
        );
        assert_eq!(
            parse_push_endpoint("rtmp://example.com:1936/app"),
            Some(("example.com".into(), 1936))
        );
        assert_eq!(parse_push_endpoint("https://example.com"), None);
        assert_eq!(parse_push_endpoint("rtmp:///stage"), None);
        assert_eq!(parse_push_endpoint(""), None);
    }
}
