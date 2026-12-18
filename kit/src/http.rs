//! A web address fetched with a time limit, through the proxy UnifyTerm gives (else the one the
//! environment names; never for this machine: [`crate::address`]), at most so many bytes, and asked only for what changed since the last time
//! (`If-None-Match`, `If-Modified-Since`).

use std::time::Duration;

use anyhow::{Context as _, Result, bail};

/// What was fetched before: the server's marks for it.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Marks {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub etag: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modified: Option<String>,
}

/// What a fetch got.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Got {
    /// The body, and its marks for the next time.
    New { body: Vec<u8>, marks: Marks },
    /// The same as last time (304).
    Same,
}

/// How to fetch.
#[derive(Debug, Clone)]
pub struct Fetcher {
    agent: ureq::Agent,
    most: u64,
}

impl Fetcher {
    /// A fetcher that waits at most `within` for each address, takes at most `most` bytes, says it
    /// is `user_agent`, and goes through `proxy` when given.
    pub fn new(within: Duration, most: u64, user_agent: &str, proxy: Option<&str>) -> Result<Self> {
        let mut config = ureq::Agent::config_builder()
            .timeout_global(Some(within))
            .http_status_as_error(false)
            .user_agent(user_agent);
        if let Some(proxy) = proxy {
            let proxy = ureq::Proxy::new(proxy)
                .with_context(|| format!("the proxy {}", crate::address::without_user(proxy)))?;
            config = config.proxy(Some(proxy));
        }
        Ok(Self {
            agent: config.build().into(),
            most,
        })
    }

    /// Fetches `url` (http or https only), saying what was fetched before.
    pub fn get(&self, url: &str, before: &Marks) -> Result<Got> {
        let lower = url.trim().to_ascii_lowercase();
        if !(lower.starts_with("https://") || lower.starts_with("http://")) {
            bail!("not a web address (http or https): {url}");
        }
        let mut request = self.agent.get(url.trim());
        if crate::address::is_loopback(url) {
            request = request.config().proxy(None).build();
        }
        if let Some(etag) = &before.etag {
            request = request.header("If-None-Match", etag);
        }
        if let Some(modified) = &before.modified {
            request = request.header("If-Modified-Since", modified);
        }
        let mut response = request.call().map_err(|error| anyhow::anyhow!("{error}"))?;
        let status = response.status().as_u16();
        if status == 304 {
            return Ok(Got::Same);
        }
        if !(200..300).contains(&status) {
            bail!("the server said {status}");
        }
        let header = |name: &str| {
            response
                .headers()
                .get(name)
                .and_then(|value| value.to_str().ok())
                .map(str::to_owned)
        };
        let marks = Marks {
            etag: header("etag"),
            modified: header("last-modified"),
        };
        let body = response
            .body_mut()
            .with_config()
            .limit(self.most)
            .read_to_vec()
            .map_err(|error| anyhow::anyhow!("reading the answer: {error}"))?;
        Ok(Got::New { body, marks })
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read as _, Write as _};

    use super::*;

    /// A server on this machine that answers one request with `body`.
    fn one_answer(body: &'static str) -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
        let address = listener.local_addr().expect("its address");
        std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut asked = [0_u8; 4096];
                let _ = stream.read(&mut asked);
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        format!("http://{address}/feed.xml")
    }

    #[test]
    fn this_machine_is_fetched_past_the_proxy() {
        // A proxy that answers nothing: through it, 127.0.0.1 would be its own machine.
        let fetcher = Fetcher::new(
            Duration::from_secs(5),
            1024,
            "test",
            Some("http://127.0.0.1:9"),
        )
        .expect("a fetcher");
        let got = fetcher
            .get(&one_answer("<rss/>"), &Marks::default())
            .expect("fetched");
        assert!(matches!(got, Got::New { body, .. } if body == b"<rss/>"));
    }
}
