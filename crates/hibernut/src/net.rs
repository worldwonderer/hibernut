//! Clients for everything hibernut does over the network, so that all of it
//! takes the same way out: the proxy in HTTPS_PROXY and the like (except for
//! NO_PROXY), else the one in the system settings. An app started from Finder
//! or the Start menu only has the latter.

use reqwest::{NoProxy, Proxy, Url};
use std::net::{IpAddr, Ipv4Addr};

/// How to reach a server.
#[derive(Debug, PartialEq)]
enum Route {
    Direct,
    Proxy(String),
    /// reqwest finds the proxy, if there is one.
    Usual,
}

/// A client for `url` and what it leads to.
pub fn client(url: &str) -> reqwest::Result<reqwest::ClientBuilder> {
    let b = reqwest::Client::builder();
    let url = &full(url);
    Ok(match route(url, |name| std::env::var(name).ok()) {
        Route::Direct => b.no_proxy(),
        Route::Proxy(p) => b.proxy(Proxy::all(p)?.no_proxy(NoProxy::from_env())),
        Route::Usual => match https_setting(url) {
            Some((p, not_for)) => b.proxy(Proxy::https(p)?.no_proxy(NoProxy::from_string(&not_for))),
            None => b,
        },
    })
}

pub fn blocking(url: &str) -> reqwest::Result<reqwest::blocking::ClientBuilder> {
    Ok(client(url)?.into())
}

/// For messages about a server that can't be reached.
pub fn proxy_hint() -> &'static str {
    if cfg!(any(target_os = "macos", windows)) {
        crate::i18n::s("hibernut 使用系统设置里的 HTTPS 代理", "hibernut uses the HTTPS proxy from your system settings")
    } else {
        crate::i18n::s("hibernut 使用环境变量 HTTPS_PROXY 里的代理", "hibernut uses the proxy in the HTTPS_PROXY variable")
    }
}

/// S3 endpoints may be given without "https://", or not at all: OpenDAL then
/// takes these.
fn full(url: &str) -> String {
    match url {
        "" => "https://s3.amazonaws.com".into(),
        _ if url.contains("://") => url.into(),
        _ => format!("https://{url}"),
    }
}

fn route(url: &str, env: impl Fn(&str) -> Option<String>) -> Route {
    let Ok(url) = Url::parse(url) else { return Route::Usual };
    // reqwest doesn't know the exceptions in the settings of macOS, and a proxy
    // has no way to a NAS at home.
    if url.host_str().is_some_and(is_near) {
        return Route::Direct;
    }
    // The system settings would go before ALL_PROXY.
    let set = |name: &str| env(name).or_else(|| env(&name.to_lowercase())).filter(|v| !v.is_empty());
    match set("ALL_PROXY") {
        // SOCKS isn't built in.
        Some(p) if set(&format!("{}_PROXY", url.scheme().to_uppercase())).is_none() && !p.starts_with("socks") => Route::Proxy(p),
        _ => Route::Usual,
    }
}

/// On this computer or in its own network.
fn is_near(host: &str) -> bool {
    let host = host.trim_matches(['[', ']']).trim_end_matches('.');
    // 100.64.0.0/10 is where Tailscale and the like put a NAS.
    let v4 = |a: Ipv4Addr| a.is_loopback() || a.is_private() || a.is_link_local() || (a.octets()[0] == 100 && a.octets()[1] & 0xc0 == 64);
    match host.parse::<IpAddr>() {
        Ok(IpAddr::V4(a)) => v4(a),
        // fc00::/7 and fe80::/10
        Ok(IpAddr::V6(a)) => a.to_ipv4_mapped().map_or(a.is_loopback() || a.segments()[0] & 0xfe00 == 0xfc00 || a.segments()[0] & 0xffc0 == 0xfe80, v4),
        // Names that only exist in a home or company network, or with Tailscale.
        Err(_) => {
            let host = host.to_lowercase();
            !host.contains('.') || [".local", ".lan", ".home.arpa", ".internal", ".localdomain", ".home", ".ts.net"].iter().any(|end| host.ends_with(end))
        }
    }
}

/// The proxy for https in the Windows settings and what it isn't for, where
/// they name one per protocol. reqwest would talk TLS to that one.
#[cfg(windows)]
fn https_setting(url: &str) -> Option<(String, String)> {
    if !url.starts_with("https:") || ["HTTPS_PROXY", "ALL_PROXY"].iter().any(|n| std::env::var_os(n).is_some_and(|v| !v.is_empty())) {
        return None;
    }
    let key = windows_registry::CURRENT_USER.open("Software\\Microsoft\\Windows\\CurrentVersion\\Internet Settings").ok()?;
    if key.get_u32("ProxyEnable").unwrap_or(0) == 0 {
        return None;
    }
    let proxy = https_part(&key.get_string("ProxyServer").ok()?)?;
    let not_for = std::env::var("NO_PROXY").ok().filter(|v| !v.is_empty());
    Some((proxy, not_for.unwrap_or_else(|| key.get_string("ProxyOverride").unwrap_or_default().replace(';', ",").replace("*.", ""))))
}

#[cfg(not(windows))]
fn https_setting(_: &str) -> Option<(String, String)> {
    None
}

/// `http=host:1;https=host:2` → `http://host:2`: it is a plain proxy that takes
/// https on.
#[cfg(any(windows, test))]
fn https_part(setting: &str) -> Option<String> {
    let p = setting.split(';').find_map(|p| p.trim().strip_prefix("https="))?;
    Some(if p.contains("://") { p.into() } else { format!("http://{p}") })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn near_servers_need_no_proxy() {
        for host in [
            "localhost", "127.0.0.1", "127.8.0.1", "[::1]", "10.1.2.3", "172.16.0.9", "172.31.0.9", "192.168.1.20", "169.254.3.4", "100.100.1.2",
            "[fd12::1]", "[fe80::1]", "[::ffff:192.168.1.2]", "nas", "NAS.local", "nas.local.",
            "nas.lan", "NAS.LAN.", "nas.home.arpa", "nas.internal", "nas.localdomain", "nas.home", "nas.tail1234.ts.net",
        ] {
            assert_eq!(route(&format!("http://{host}:5005/dav"), |_| Some("http://proxy:1".into())), Route::Direct, "{host}");
        }
        for host in ["dav.example.com", "172.32.0.1", "11.0.0.1", "100.128.0.1", "8.8.8.8", "[2001:db8::1]", "local.example.com", "notlocal.com", "lan.example.com", "nas.mylan", "ts.net.example.com"] {
            assert_eq!(route(&format!("https://{host}/dav"), |_| None), Route::Usual, "{host}");
        }
        assert_eq!(route(&full("192.168.1.20:9000"), |_| None), Route::Direct);
        assert_eq!(route(&full("s3.example.com"), |_| None), Route::Usual);
    }

    /// The Windows setting only counts for what is known to be https.
    #[test]
    fn an_endpoint_without_a_scheme_is_https() {
        assert_eq!(full("abc.r2.cloudflarestorage.com"), "https://abc.r2.cloudflarestorage.com");
        assert_eq!(full(""), "https://s3.amazonaws.com");
        assert_eq!(full("http://nas:9000"), "http://nas:9000");
    }

    #[test]
    fn all_proxy_counts_unless_there_is_a_closer_one() {
        let with = |vars: &'static [(&str, &str)]| route("https://example.com", |n| vars.iter().find(|v| v.0 == n).map(|v| v.1.to_string()));
        assert_eq!(with(&[("ALL_PROXY", "http://p:1")]), Route::Proxy("http://p:1".into()));
        assert_eq!(with(&[("all_proxy", "p:1"), ("HTTP_PROXY", "http://q:1"), ("HTTPS_PROXY", "")]), Route::Proxy("p:1".into()));
        assert_eq!(with(&[("ALL_PROXY", "http://p:1"), ("https_proxy", "http://q:1")]), Route::Usual);
        assert_eq!(with(&[("ALL_PROXY", "socks5://p:1")]), Route::Usual);
    }

    #[test]
    fn a_proxy_per_protocol_is_a_plain_one() {
        assert_eq!(https_part("http=127.0.0.1:1; https=127.0.0.1:2;socks=127.0.0.1:3").as_deref(), Some("http://127.0.0.1:2"));
        assert_eq!(https_part("https=http://127.0.0.1:2").as_deref(), Some("http://127.0.0.1:2"));
        // One for everything: reqwest does that right.
        assert_eq!(https_part("127.0.0.1:2"), None);
    }
}
