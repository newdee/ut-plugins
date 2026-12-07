//! What a web address names: this machine (loopback) or another. A request to this machine never
//! goes through a proxy, whether UnifyTerm's or the environment's (`ALL_PROXY`, `HTTPS_PROXY`):
//! through one, `127.0.0.1` is the proxy's own machine, never this one, and a server on this
//! machine (an MCP server, a feed of one's own) cannot be reached.

use std::net::IpAddr;

/// Whether `url` (`scheme://[user@]host[:port]/…`) names this machine: `localhost` or a name
/// under it (RFC 6761), or a loopback address (`127.0.0.0/8`, `::1`, also as `::ffff:127.0.0.1`).
#[must_use]
pub fn is_loopback(url: &str) -> bool {
    let url = url.trim();
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host_port = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    let host = match host_port.strip_prefix('[') {
        Some(inside) => inside.split(']').next().unwrap_or_default(),
        None => host_port.split(':').next().unwrap_or_default(),
    };
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    host == "localhost"
        || host.ends_with(".localhost")
        || host.parse::<IpAddr>().is_ok_and(|ip| match ip {
            IpAddr::V6(v6) => {
                v6.is_loopback() || v6.to_ipv4_mapped().is_some_and(|v4| v4.is_loopback())
            }
            IpAddr::V4(v4) => v4.is_loopback(),
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_machine_is_known_by_its_names_and_addresses() {
        for url in [
            "http://127.0.0.1:8123/mcp",
            "http://127.9.9.9/",
            "https://localhost/feed.xml",
            "http://LOCALHOST.:80",
            "http://api.localhost:3000/mcp",
            "http://[::1]:8000/mcp",
            "http://[::ffff:127.0.0.1]/",
            "http://user:key@127.0.0.1:9/mcp?key=x",
            " http://127.0.0.1 ",
        ] {
            assert!(is_loopback(url), "{url}");
        }
        for url in [
            "https://example.com/mcp",
            "http://10.0.0.5:8000/",
            "http://192.168.1.2/",
            "http://[2001:db8::1]/",
            "http://localhost.example.com/",
            "http://notlocalhost/",
            "http://example.com/redirect?to=http://127.0.0.1/",
            "http://127.0.0.1@example.com/",
            "http://0.0.0.0/",
            "",
        ] {
            assert!(!is_loopback(url), "{url}");
        }
    }
}
