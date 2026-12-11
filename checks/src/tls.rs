//! A TLS handshake that keeps the chain as the server sent it, verifies it against the trusted
//! roots (webpki-roots, the system's, and a file the person names) without failing on it, and
//! reads each certificate's fields with x509-parser.

use std::io::Write as _;
use std::net::{SocketAddr, TcpStream, ToSocketAddrs as _};
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock, PoisonError, mpsc};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, anyhow};
use rustls::client::WebPkiServerVerifier;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::CryptoProvider;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{DigitallySignedStruct, RootCertStore, SignatureScheme};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use x509_parser::prelude::{FromDer as _, GeneralName, X509Certificate};
use x509_parser::public_key::PublicKey;

/// A certificate's fields, as the views show them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Certificate {
    pub subject: String,
    pub issuer: String,
    /// Milliseconds.
    pub not_before: i64,
    pub not_after: i64,
    /// The names it covers (DNS names and addresses).
    pub names: Vec<String>,
    pub key: String,
    pub serial: String,
    pub sha256: String,
    pub key_usage: Vec<String>,
}

/// What a handshake found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Chain {
    /// Leaf first, as served.
    pub certificates: Vec<Certificate>,
    /// Why it is not trusted; none: it is.
    pub untrusted: Option<String>,
    pub version: String,
}

fn provider() -> Arc<CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

/// The certificates trusted: the system's, then those of the PEM file `extra` (a private CA).
/// None: the system has no store to read (a small container), and webpki-roots is trusted.
/// HTTP checks trust the same.
#[must_use]
pub fn trusted(extra: Option<&Path>) -> Vec<CertificateDer<'static>> {
    static SYSTEM: OnceLock<Vec<CertificateDer<'static>>> = OnceLock::new();
    let mut trusted = SYSTEM
        .get_or_init(|| rustls_native_certs::load_native_certs().certs)
        .clone();
    if let Some(path) = extra
        && let Ok(text) = std::fs::read(path)
    {
        trusted.extend(
            rustls::pki_types::pem::PemObject::pem_slice_iter(&text).filter_map(Result::ok),
        );
    }
    trusted
}

fn roots(extra: Option<&Path>) -> Arc<RootCertStore> {
    let trusted = trusted(extra);
    let mut roots = RootCertStore::empty();
    if trusted.is_empty() {
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    } else {
        roots.add_parsable_certificates(trusted);
    }
    Arc::new(roots)
}

/// Keeps the chain and the verdict, and lets the handshake go on either way.
#[derive(Debug)]
struct Keeping {
    inner: Arc<WebPkiServerVerifier>,
    chain: Mutex<Vec<Vec<u8>>>,
    verdict: Mutex<Option<String>>,
}

impl ServerCertVerifier for Keeping {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        ocsp: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        let mut chain = vec![end_entity.to_vec()];
        chain.extend(intermediates.iter().map(|one| one.to_vec()));
        *self.chain.lock().unwrap_or_else(PoisonError::into_inner) = chain;
        let verdict = self
            .inner
            .verify_server_cert(end_entity, intermediates, server_name, ocsp, now)
            .err()
            .map(|error| untrusted_text(&error));
        *self.verdict.lock().unwrap_or_else(PoisonError::into_inner) = verdict;
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.inner.verify_tls12_signature(message, cert, dss)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.inner.verify_tls13_signature(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.inner.supported_verify_schemes()
    }
}

/// Why a chain is not trusted, in plain words.
fn untrusted_text(error: &rustls::Error) -> String {
    use rustls::CertificateError as Why;
    match error {
        rustls::Error::InvalidCertificate(why) => match why {
            Why::Expired | Why::ExpiredContext { .. } => "expired".to_owned(),
            Why::NotValidYet | Why::NotValidYetContext { .. } => "not valid yet".to_owned(),
            Why::UnknownIssuer => "unknown issuer".to_owned(),
            Why::NotValidForName | Why::NotValidForNameContext { .. } => {
                "it does not cover this name".to_owned()
            }
            Why::Revoked => "revoked".to_owned(),
            Why::BadSignature => "bad signature".to_owned(),
            other => format!("{other:?}"),
        },
        other => other.to_string(),
    }
}

/// The time left until `until`; an error when none is.
pub fn left(until: Instant) -> Result<Duration> {
    let left = until.saturating_duration_since(Instant::now());
    if left.is_zero() {
        return Err(anyhow!("timed out"));
    }
    Ok(left)
}

/// The addresses of `host:port`, looked up before `until`. The system's resolver keeps no time of
/// ours: it is asked on a thread of its own and waited for no longer (the thread ends when the
/// resolver gives up).
pub fn addresses(host: &str, port: u16, until: Instant) -> Result<Vec<SocketAddr>> {
    let (told, answer) = mpsc::channel();
    let name = host.to_owned();
    std::thread::spawn(move || {
        let found = (name.as_str(), port)
            .to_socket_addrs()
            .map(Iterator::collect::<Vec<SocketAddr>>);
        let _ = told.send(found);
    });
    let found = match answer.recv_timeout(left(until)?) {
        Ok(found) => found.with_context(|| format!("{host}: no such host"))?,
        Err(_) => return Err(anyhow!("{host}: no answer from the name lookup")),
    };
    if found.is_empty() {
        return Err(anyhow!("{host}: no such host"));
    }
    Ok(found)
}

/// An even share of `left` for each of the `still` addresses to try: one that does not answer (an
/// IPv6 address without a route) leaves time for the next.
fn share(left: Duration, still: usize) -> Duration {
    (left / u32::try_from(still.max(1)).unwrap_or(u32::MAX)).max(Duration::from_millis(1))
}

/// A connection to the first of `addresses` that takes one before `until`: each tried with its
/// share of the time left, so all of them together keep to it.
pub fn connect(addresses: &[SocketAddr], until: Instant) -> Result<TcpStream> {
    let mut last = None;
    for (at, address) in addresses.iter().enumerate() {
        let Ok(left) = left(until) else { break };
        match TcpStream::connect_timeout(address, share(left, addresses.len() - at)) {
            Ok(stream) => return Ok(stream),
            Err(error) => last = Some(error),
        }
    }
    Err(last.map_or_else(|| anyhow!("timed out"), |error| anyhow!(error)))
}

/// `socket`, each read and write given the time left until `until`: a server that answers a byte
/// at a time still ends at it.
pub struct Bounded<'a> {
    pub socket: &'a TcpStream,
    pub until: Instant,
}

impl Bounded<'_> {
    fn ready(&self) -> std::io::Result<()> {
        let left = self.until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "timed out",
            ));
        }
        self.socket.set_read_timeout(Some(left))?;
        self.socket.set_write_timeout(Some(left))
    }
}

impl std::io::Read for Bounded<'_> {
    fn read(&mut self, into: &mut [u8]) -> std::io::Result<usize> {
        self.ready()?;
        (&mut &*self.socket).read(into)
    }
}

impl std::io::Write for Bounded<'_> {
    fn write(&mut self, from: &[u8]) -> std::io::Result<usize> {
        self.ready()?;
        (&mut &*self.socket).write(from)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        (&mut &*self.socket).flush()
    }
}

/// A handshake with `host:port`: the chain served, whether it is trusted, the TLS version; and
/// how long it took, from looking up the host to the handshake's end (the roots made ready
/// before: the system's are read from its store, the first time slowly).
pub fn handshake(
    host: &str,
    port: u16,
    timeout: Duration,
    extra_roots: Option<&Path>,
) -> Result<(Chain, Duration)> {
    let inner = WebPkiServerVerifier::builder_with_provider(roots(extra_roots), provider())
        .build()
        .map_err(|error| anyhow!("{error}"))?;
    let keeping = Arc::new(Keeping {
        inner,
        chain: Mutex::new(Vec::new()),
        verdict: Mutex::new(None),
    });
    let config = rustls::ClientConfig::builder_with_provider(provider())
        .with_safe_default_protocol_versions()
        .map_err(|error| anyhow!("{error}"))?
        .dangerous()
        .with_custom_certificate_verifier(Arc::clone(&keeping) as Arc<dyn ServerCertVerifier>)
        .with_no_client_auth();
    let name =
        ServerName::try_from(host.to_owned()).map_err(|_| anyhow!("{host}: not a host name"))?;
    let mut connection = rustls::ClientConnection::new(Arc::new(config), name)
        .map_err(|error| anyhow!("{error}"))?;
    let started = Instant::now();
    let until = started + timeout;
    let socket = connect(&addresses(host, port, until)?, until)?;
    let mut socket = Bounded {
        socket: &socket,
        until,
    };
    while connection.is_handshaking() {
        connection
            .complete_io(&mut socket)
            .map_err(|error| anyhow!("TLS: {error}"))?;
    }
    let version = connection
        .protocol_version()
        .map(|version| {
            format!("{version:?}")
                .replace("TLSv1_", "TLS 1.")
                .replace("TLSv", "TLS ")
        })
        .unwrap_or_default();
    let took = started.elapsed();
    connection.send_close_notify();
    let _ = connection.complete_io(&mut socket);
    let _ = socket.flush();
    let chain = keeping
        .chain
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    let untrusted = keeping
        .verdict
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    Ok((
        Chain {
            certificates: chain.iter().filter_map(|der| certificate(der)).collect(),
            untrusted,
            version,
        },
        took,
    ))
}

/// The fields of a certificate in DER; none: it cannot be read.
#[must_use]
pub fn certificate(der: &[u8]) -> Option<Certificate> {
    let (_, cert) = X509Certificate::from_der(der).ok()?;
    let common_name = |name: &x509_parser::x509::X509Name<'_>| {
        name.iter_common_name()
            .next()
            .and_then(|cn| cn.as_str().ok())
            .map_or_else(|| name.to_string(), str::to_owned)
    };
    let mut names = Vec::new();
    if let Ok(Some(alternative)) = cert.subject_alternative_name() {
        for name in &alternative.value.general_names {
            match name {
                GeneralName::DNSName(dns) => names.push((*dns).to_owned()),
                GeneralName::IPAddress(bytes) => match bytes.len() {
                    4 => names.push(
                        std::net::Ipv4Addr::new(bytes[0], bytes[1], bytes[2], bytes[3]).to_string(),
                    ),
                    16 => {
                        let mut octets = [0u8; 16];
                        octets.copy_from_slice(bytes);
                        names.push(std::net::Ipv6Addr::from(octets).to_string());
                    }
                    _ => {}
                },
                _ => {}
            }
        }
    }
    let key = match cert.public_key().parsed() {
        Ok(PublicKey::RSA(rsa)) => format!("RSA {}", rsa.key_size()),
        Ok(PublicKey::EC(ec)) => format!("EC {}", ec.key_size()),
        Ok(other) => format!("{other:?}")
            .split(['(', ' '])
            .next()
            .unwrap_or_default()
            .to_owned(),
        Err(_) => String::new(),
    };
    let mut key_usage = Vec::new();
    if let Ok(Some(usage)) = cert.key_usage() {
        let flags = usage.value;
        for (on, name) in [
            (flags.digital_signature(), "digital signature"),
            (flags.key_encipherment(), "key encipherment"),
            (flags.key_cert_sign(), "certificate signing"),
        ] {
            if on {
                key_usage.push(name.to_owned());
            }
        }
    }
    let digest = Sha256::digest(der);
    Some(Certificate {
        subject: common_name(cert.subject()),
        issuer: common_name(cert.issuer()),
        not_before: cert.validity().not_before.timestamp() * 1000,
        not_after: cert.validity().not_after.timestamp() * 1000,
        names,
        key,
        serial: cert.raw_serial_as_string(),
        sha256: digest
            .iter()
            .map(|byte| format!("{byte:02X}"))
            .collect::<Vec<_>>()
            .join(":"),
        key_usage,
    })
}

/// Whole days from `now` to `until` (both milliseconds), rounded down; negative once past.
#[must_use]
pub fn days_left(until: i64, now: i64) -> i64 {
    (until - now).div_euclid(24 * 60 * 60 * 1000)
}

#[cfg(test)]
pub mod tests {
    use std::io::Read as _;
    use std::net::TcpListener;

    use super::*;

    /// A server on this machine that, on each connection, once asked, sends `first` and then a
    /// byte each 100 ms for 5 s: each read is quick, the whole is slow. Its port.
    pub fn dripping(first: &'static [u8]) -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
        let port = listener.local_addr().expect("its address").port();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { return };
                std::thread::spawn(move || {
                    let mut asked = [0_u8; 512];
                    let _ = stream.read(&mut asked);
                    let _ = stream.write_all(first);
                    for _ in 0..50 {
                        std::thread::sleep(Duration::from_millis(100));
                        if stream.write_all(b"\0").is_err() {
                            return;
                        }
                    }
                });
            }
        });
        port
    }

    #[test]
    fn a_handshake_ends_at_its_timeout_however_the_server_drips() {
        // A TLS record's head that promises 16 KiB, then a byte at a time.
        let port = dripping(&[0x16, 0x03, 0x03, 0x40, 0x00]);
        let started = Instant::now();
        let done = handshake("127.0.0.1", port, Duration::from_secs(1), None);
        assert!(done.is_err());
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "{:?}",
            started.elapsed()
        );
    }

    #[test]
    fn each_address_gets_its_share_of_the_time_left() {
        let ten = Duration::from_secs(10);
        assert_eq!(share(ten, 1), ten, "the last gets all that is left");
        assert_eq!(share(ten, 2), Duration::from_secs(5));
        assert_eq!(share(ten, 0), ten);
        assert_eq!(share(Duration::ZERO, 3), Duration::from_millis(1));
    }

    #[test]
    fn connections_keep_to_one_time_however_many_addresses() {
        // Ports nobody listens on refuse at once: the time is what is left, not each one's.
        let until = Instant::now();
        let refused: Vec<SocketAddr> = vec!["127.0.0.1:9".parse().expect("an address")];
        let done = connect(&refused, until);
        assert_eq!(
            done.err().map(|error| error.to_string()).as_deref(),
            Some("timed out"),
            "no time left: not tried"
        );
    }
}
