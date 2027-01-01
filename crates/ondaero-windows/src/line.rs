// SPDX-License-Identifier: GPL-3.0-or-later

//! Ondaero Hub over TLS (docs/protocol.md in ondaero-hub). A self-hosted hub makes its own certificate, and this
//! computer pins its SHA-256 instead of asking a certificate authority. The pin comes from joining (the proof binds
//! the code to the certificate seen), or, moving from the first version, from the first line this computer's own
//! token opened. A cloud hub (an Ondaero account) has a public certificate instead, checked as Windows checks any
//! site's: against its own roots, for the hub's host name. For testing alone, a cloud hub on this computer is reached
//! without TLS (`http://127.0.0.1:…`), and never one anywhere else.

use std::io::{self, Read, Write};
use std::net::{IpAddr, TcpStream, ToSocketAddrs};
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::CryptoProvider;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{ClientConfig, ClientConnection, DigitallySignedStruct, SignatureScheme, StreamOwned};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The hub's TLS port.
pub const PORT: u16 = 47801;
/// HTTPS's port, a cloud hub's.
pub const HTTPS_PORT: u16 = 443;

/// How a hub's line is trusted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trust {
    /// A self-hosted hub's own certificate, pinned (none yet: only while moving over or joining).
    Pinned,
    /// A cloud hub's public certificate, checked against Windows' roots and for the host's name.
    Public,
    /// No TLS: only to a hub on this computer (testing a cloud hub), refused for any other host.
    Plain,
}

/// Checks the hub's certificate: against the pinned fingerprint (with none, only while moving over or joining, it
/// notes the one it saw), or as Windows checks a site's; or, for a hub on this computer only, there is none.
#[derive(Debug)]
pub struct Pin {
    trust: Trust,
    expected: Option<String>,
    seen: Mutex<Option<String>>,
    provider: Arc<CryptoProvider>,
}

/// The ring provider: no cmake or NASM to build, and the hub's own key exchange is classical anyway.
fn provider() -> Arc<CryptoProvider> {
    static PROVIDER: OnceLock<Arc<CryptoProvider>> = OnceLock::new();
    PROVIDER
        .get_or_init(|| {
            #[allow(deprecated)]
            Arc::new(rustls::crypto::ring::default_provider())
        })
        .clone()
}

/// Windows' own check of a site's certificate (its roots, the name, revocation as Windows does it).
fn system() -> Result<&'static rustls_platform_verifier::Verifier, rustls::Error> {
    static SYSTEM: OnceLock<Option<rustls_platform_verifier::Verifier>> = OnceLock::new();
    SYSTEM
        .get_or_init(|| rustls_platform_verifier::Verifier::new(provider()).ok())
        .as_ref()
        .ok_or_else(|| rustls::Error::General("the system's certificates can't be read".into()))
}

impl Pin {
    pub fn new(expected: Option<&str>) -> Arc<Self> {
        Arc::new(Self {
            trust: Trust::Pinned,
            expected: expected
                .filter(|text| !text.is_empty())
                .map(str::to_ascii_lowercase),
            seen: Mutex::new(None),
            provider: provider(),
        })
    }

    /// A cloud hub's: its certificate checked as Windows checks any site's, nothing pinned.
    pub fn public() -> Arc<Self> {
        Arc::new(Self {
            trust: Trust::Public,
            ..Self::bare()
        })
    }

    /// No TLS at all: a line is opened only to this computer itself.
    pub fn plain() -> Arc<Self> {
        Arc::new(Self {
            trust: Trust::Plain,
            ..Self::bare()
        })
    }

    fn bare() -> Self {
        Self {
            trust: Trust::Pinned,
            expected: None,
            seen: Mutex::new(None),
            provider: provider(),
        }
    }

    #[cfg(test)]
    pub fn trust(&self) -> Trust {
        self.trust
    }

    /// The fingerprint of the certificate the last line showed (a pinned line's only).
    pub fn seen(&self) -> Option<String> {
        self.seen.lock().ok().and_then(|seen| seen.clone())
    }
}

impl ServerCertVerifier for Pin {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        ocsp_response: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        match self.trust {
            Trust::Public => {
                return system()?.verify_server_cert(
                    end_entity,
                    intermediates,
                    server_name,
                    ocsp_response,
                    now,
                );
            }
            Trust::Plain => {
                return Err(rustls::Error::General("no TLS on this line".into()));
            }
            Trust::Pinned => {}
        }
        let got = sha256_hex(end_entity.as_ref());
        if let Ok(mut seen) = self.seen.lock() {
            *seen = Some(got.clone());
        }
        match &self.expected {
            Some(expected) if !same(expected, &got) => Err(rustls::Error::General(
                "not the Ondaero Hub this computer is paired with".into(),
            )),
            _ => Ok(ServerCertVerified::assertion()),
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

/// A line to the hub: TLS, or (to this computer only) plain TCP.
#[derive(Debug)]
pub enum Line {
    Tls(Box<StreamOwned<ClientConnection, TcpStream>>),
    Plain(TcpStream),
}

impl Line {
    /// The TCP connection under it (for its time-outs).
    pub fn sock(&self) -> &TcpStream {
        match self {
            Self::Tls(line) => &line.sock,
            Self::Plain(tcp) => tcp,
        }
    }
}

impl Read for Line {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Tls(line) => line.read(buffer),
            Self::Plain(tcp) => tcp.read(buffer),
        }
    }
}

impl Write for Line {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        match self {
            Self::Tls(line) => line.write(bytes),
            Self::Plain(tcp) => tcp.write(bytes),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            Self::Tls(line) => line.flush(),
            Self::Plain(tcp) => tcp.flush(),
        }
    }
}

fn other(error: impl std::fmt::Display) -> io::Error {
    io::Error::other(error.to_string())
}

/// Whether `host` names this computer itself: `localhost`, `127.0.0.1` (any of 127/8) or `::1`.
pub fn loopback(host: &str) -> bool {
    let host = host.trim_start_matches('[').trim_end_matches(']');
    host.eq_ignore_ascii_case("localhost")
        || host
            .parse::<IpAddr>()
            .is_ok_and(|address| address.is_loopback())
}

/// A line to the hub at `host`, its certificate checked by `pin` before anything is said. A plain line only to this
/// computer: any other host (or a name that leads elsewhere) is refused before a byte goes out.
pub fn open(host: &str, port: u16, pin: &Arc<Pin>, timeout: Duration) -> io::Result<Line> {
    if pin.trust == Trust::Plain && !loopback(host) {
        return Err(other("a hub without TLS is reached only on this computer"));
    }
    let at = (host, port)
        .to_socket_addrs()?
        .find(|at| pin.trust != Trust::Plain || at.ip().is_loopback())
        .ok_or_else(|| other("no address"))?;
    let tcp = TcpStream::connect_timeout(&at, timeout)?;
    tcp.set_read_timeout(Some(Duration::from_secs(10)))?;
    tcp.set_write_timeout(Some(Duration::from_secs(30)))?;
    if pin.trust == Trust::Plain {
        return Ok(Line::Plain(tcp));
    }
    let config = ClientConfig::builder_with_provider(pin.provider.clone())
        .with_safe_default_protocol_versions()
        .map_err(other)?
        .dangerous()
        .with_custom_certificate_verifier(pin.clone())
        .with_no_client_auth();
    let name = ServerName::try_from(host.to_owned()).map_err(other)?;
    let connection = ClientConnection::new(Arc::new(config), name).map_err(other)?;
    let mut line = StreamOwned::new(connection, tcp);
    while line.conn.is_handshaking() {
        line.conn.complete_io(&mut line.sock)?;
    }
    Ok(Line::Tls(Box::new(line)))
}

/// "host:port" for a request's Host line (an IPv6 host in brackets); HTTPS's own port left out, as browsers do.
pub fn authority(host: &str, port: u16) -> String {
    let host = if host.contains(':') {
        format!("[{host}]")
    } else {
        host.to_owned()
    };
    if port == HTTPS_PORT {
        host
    } else {
        format!("{host}:{port}")
    }
}

/// One request and its answer: the status and the body as JSON (a body that isn't JSON as a string, none as null).
#[expect(
    clippy::too_many_arguments,
    reason = "one plain HTTP call; a struct for it would only rename them"
)]
pub fn request(
    host: &str,
    port: u16,
    pin: &Arc<Pin>,
    method: &str,
    path: &str,
    token: Option<&str>,
    body: Option<&Value>,
    wait: Duration,
) -> io::Result<(u16, Value)> {
    let mut line = open(host, port, pin, Duration::from_secs(5))?;
    line.sock().set_read_timeout(Some(wait))?;
    let body = body.map(Value::to_string).unwrap_or_default();
    let auth = token
        .map(|token| format!("Authorization: Bearer {token}\r\n"))
        .unwrap_or_default();
    let head = format!(
        "{method} {path} HTTP/1.1\r\nHost: {}\r\n{auth}Content-Type: application/json\r\nContent-Length: {}\r\n\
         Connection: close\r\n\r\n",
        authority(host, port),
        body.len()
    );
    line.write_all(head.as_bytes())?;
    line.write_all(body.as_bytes())?;
    line.flush()?;
    let mut answer = Vec::new();
    // The hub may close without TLS's goodbye: what came is the answer.
    match line.read_to_end(&mut answer) {
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::UnexpectedEof && !answer.is_empty() => {}
        Err(error) => return Err(error),
    }
    parse_answer(&answer).ok_or_else(|| other("not an answer"))
}

/// An answer's status and body; a body sent in chunks (as a proxy in front of a cloud hub may) put together first.
fn parse_answer(answer: &[u8]) -> Option<(u16, Value)> {
    let at = answer.windows(4).position(|w| w == b"\r\n\r\n")?;
    let head = String::from_utf8_lossy(&answer[..at]);
    let mut body = answer[at + 4..].to_vec();
    let status = head.split(' ').nth(1)?.parse().ok()?;
    let chunked = head.lines().skip(1).any(|line| {
        line.split_once(':').is_some_and(|(key, value)| {
            key.trim().eq_ignore_ascii_case("transfer-encoding")
                && value.to_ascii_lowercase().contains("chunked")
        })
    });
    if chunked {
        body = unchunked(&body)?;
    }
    let text = String::from_utf8_lossy(&body);
    let text = text.trim();
    let value = match serde_json::from_str(text) {
        Ok(value) => value,
        Err(_) if text.is_empty() => Value::Null,
        Err(_) => Value::String(text.to_owned()),
    };
    Some((status, value))
}

/// A chunked body's bytes, in order.
fn unchunked(mut body: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    loop {
        let end = body.windows(2).position(|w| w == b"\r\n")?;
        let size = std::str::from_utf8(&body[..end]).ok()?;
        let size = usize::from_str_radix(size.split(';').next()?.trim(), 16).ok()?;
        body = &body[end + 2..];
        if size == 0 {
            return Some(out);
        }
        out.extend_from_slice(body.get(..size)?);
        body = body.get(size + 2..)?;
    }
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    hex(ring::digest::digest(&ring::digest::SHA256, bytes).as_ref())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn same(a: &str, b: &str) -> bool {
    use subtle::ConstantTimeEq;
    a.len() == b.len() && bool::from(a.as_bytes().ct_eq(b.as_bytes()))
}

/// An invite code as typed or scanned: letters and digits, upper case.
pub fn normal(code: &str) -> String {
    code.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

/// What proves this computer holds the invite `code`, bound to the certificate it saw (the code never travels).
pub fn proof(code: &str, fingerprint: &str) -> String {
    let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA256, normal(code).as_bytes());
    hex(ring::hmac::sign(&key, format!("ondaero-join:{fingerprint}").as_bytes()).as_ref())
}

/// "http://10.0.0.5:47800/x", "[fd00::1]:80", "hub.local" → the host alone.
pub fn host_of(line: &str) -> Option<String> {
    let line = line.trim();
    let rest = line.split_once("://").map_or(line, |(_, rest)| rest);
    let rest = rest.split(['/', '?']).next().unwrap_or_default();
    if rest.is_empty() {
        return None;
    }
    if let Some(inner) = rest.strip_prefix('[') {
        return inner
            .split(']')
            .next()
            .filter(|host| !host.is_empty())
            .map(str::to_owned);
    }
    let host = if rest.matches(':').count() == 1 {
        rest.split(':').next().unwrap_or_default()
    } else {
        rest
    };
    (!host.is_empty()).then(|| host.to_owned())
}

/// Which hub this computer belongs to (`hub.json`); moving from the first version, the hosts of `hub.txt` with no pin
/// yet. A self-hosted hub's certificate is pinned (`fingerprint`); a cloud hub's is public (`"tls": "public"`), or,
/// testing one on this computer, there is no TLS (`"tls": "plain"`); a file from before cloud hubs has no `tls` and is
/// a pinned one's.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Hub {
    pub hosts: Vec<String>,
    pub port: u16,
    #[serde(default)]
    pub fingerprint: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub role: String,
    /// "public" or "plain" for a cloud hub; empty (left out of the file) for a pinned one.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub tls: String,
    /// A cloud hub's: the account's e-mail.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub email: String,
}

/// `Hub::tls`'s words.
pub const TLS_PUBLIC: &str = "public";
pub const TLS_PLAIN: &str = "plain";

impl Hub {
    pub fn load(dir: &Path) -> Option<Self> {
        if let Some(hub) = std::fs::read_to_string(dir.join("hub.json"))
            .ok()
            .and_then(|text| serde_json::from_str::<Hub>(&text).ok())
            .filter(|hub| !hub.hosts.is_empty())
        {
            return Some(hub);
        }
        let hosts: Vec<String> = std::fs::read_to_string(dir.join("hub.txt"))
            .ok()?
            .lines()
            .filter(|line| !line.trim().is_empty() && !line.trim().starts_with('#'))
            .filter_map(host_of)
            .fold(Vec::new(), |mut hosts, host| {
                if !hosts.contains(&host) {
                    hosts.push(host);
                }
                hosts
            });
        (!hosts.is_empty()).then(|| Hub {
            hosts,
            port: PORT,
            ..Hub::default()
        })
    }

    /// Kept in `hub.json`. The first version's `hub.txt` stays, for a hub that still has its line: the phone's news
    /// comes by it (win/dongles.rs) only while protocol 2 is down.
    pub fn save(&self, dir: &Path) -> io::Result<()> {
        // Whole or not at all: half a file would leave this computer without its hub.
        let bytes = serde_json::to_vec_pretty(self).map_err(other)?;
        crate::local_tasks::write(dir, "hub.json", Some(&bytes))
    }

    /// First pairing installs configuration only if no prior configuration occupies the path.
    pub fn save_new(&self, dir: &Path) -> io::Result<()> {
        use std::io::Write;
        let bytes = serde_json::to_vec_pretty(self).map_err(other)?;
        let path = dir.join("hub.json");
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)?;
        if let Err(error) = file.write_all(&bytes).and_then(|_| file.sync_all()) {
            drop(file);
            let _ = std::fs::remove_file(path);
            return Err(error);
        }
        Ok(())
    }

    /// Out of this computer: it joins again with a new code.
    pub fn forget(dir: &Path) {
        let _ = std::fs::remove_file(dir.join("hub.json"));
        let _ = std::fs::remove_file(dir.join("hub.txt"));
    }

    pub fn pinned(&self) -> bool {
        self.tls.is_empty() && !self.fingerprint.is_empty()
    }

    /// How its line is trusted, as the file says. A `tls` this version doesn't know is none of these: `trusted`
    /// refuses it.
    pub fn trust(&self) -> Option<Trust> {
        match self.tls.as_str() {
            "" => Some(Trust::Pinned),
            TLS_PUBLIC => Some(Trust::Public),
            TLS_PLAIN => Some(Trust::Plain),
            _ => None,
        }
    }

    /// An Ondaero account's hub (a cloud hub), not a self-hosted one.
    pub fn cloud(&self) -> bool {
        matches!(self.trust(), Some(Trust::Public | Trust::Plain))
    }

    /// Whether this computer may talk to it as its own: a pinned certificate, a public one, or a plain line to this
    /// computer alone. Not: the first version's hosts with no pin yet, a plain line anywhere else, a `tls` unknown.
    pub fn trusted(&self) -> bool {
        match self.trust() {
            Some(Trust::Pinned) => self.pinned(),
            Some(Trust::Public) => true,
            Some(Trust::Plain) => self.hosts.iter().all(|host| loopback(host)),
            None => false,
        }
    }

    pub fn pin(&self) -> Arc<Pin> {
        match self.trust() {
            Some(Trust::Public) => Pin::public(),
            Some(Trust::Plain) => Pin::plain(),
            // An unknown kind is checked as a pinned one: with no fingerprint, its line is never trusted as its own.
            _ => Pin::new(self.pinned().then_some(self.fingerprint.as_str())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_proof_is_the_hubs() {
        // ondaero_hub.joining.proof("abcd-efgh-jklm", "ab" * 32)
        assert_eq!(
            proof("abcd-efgh-jklm", &"ab".repeat(32)),
            "d9fc8857db169aa15617f5f3d8b49882a982dc9dd30898f538037598a975efb7"
        );
    }

    #[test]
    fn hosts_come_out_of_any_address() {
        assert_eq!(
            host_of("http://10.0.0.5:47800/x").as_deref(),
            Some("10.0.0.5")
        );
        assert_eq!(host_of("[fd00::1]:80").as_deref(), Some("fd00::1"));
        assert_eq!(host_of("fd00::1").as_deref(), Some("fd00::1"));
        assert_eq!(host_of("hub.local").as_deref(), Some("hub.local"));
        assert_eq!(host_of("  "), None);
        assert_eq!(authority("fd00::1", 1), "[fd00::1]:1");
    }

    #[test]
    fn the_first_versions_lines_become_hosts_without_a_pin() {
        let dir = std::env::temp_dir().join(format!("ondaero-line-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("hub.txt"),
            "http://10.0.0.5:47800\n# away\nhttp://10.0.0.5:47800\nhub.lan\n",
        )
        .unwrap();
        let hub = Hub::load(&dir).unwrap();
        assert_eq!(hub.hosts, ["10.0.0.5", "hub.lan"]);
        assert!(!hub.pinned());
        let pinned = Hub {
            fingerprint: "ab".repeat(32),
            ..hub
        };
        pinned.save(&dir).unwrap();
        assert!(dir.join("hub.txt").exists());
        assert_eq!(Hub::load(&dir).unwrap(), pinned);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_answer_is_read() {
        let (status, body) =
            parse_answer(b"HTTP/1.1 403 Forbidden\r\nX: y\r\n\r\n{\"a\":1}").unwrap();
        assert_eq!(status, 403);
        assert_eq!(body["a"], 1);
    }

    #[test]
    fn codes_are_read_however_typed() {
        assert_eq!(normal(" abcd-efgh jklm "), "ABCDEFGHJKLM");
    }

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("ondaero-line-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_hub_file_from_before_cloud_hubs_is_still_a_pinned_one() {
        let dir = scratch("old");
        std::fs::write(
            dir.join("hub.json"),
            format!(
                r#"{{"hosts": ["hub.example.test"], "port": 47801, "fingerprint": "{}", "name": "Home",
                    "role": "owner"}}"#,
                "ab".repeat(32)
            ),
        )
        .unwrap();
        let hub = Hub::load(&dir).unwrap();
        assert_eq!(hub.trust(), Some(Trust::Pinned));
        assert!(hub.pinned() && hub.trusted() && !hub.cloud());
        assert_eq!(hub.pin().trust(), Trust::Pinned);
        // Saved again, it says nothing of TLS: an older version reads it as before.
        hub.save(&dir).unwrap();
        let text = std::fs::read_to_string(dir.join("hub.json")).unwrap();
        assert!(!text.contains("tls") && !text.contains("email"), "{text}");
        assert_eq!(Hub::load(&dir).unwrap(), hub);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_cloud_hub_is_kept_with_its_kind_of_tls_and_account() {
        let dir = scratch("cloud");
        let hub = Hub {
            hosts: vec!["hub.example.test".into()],
            port: HTTPS_PORT,
            name: "Ondaero".into(),
            role: "owner".into(),
            tls: TLS_PUBLIC.into(),
            email: "anna@example.test".into(),
            ..Hub::default()
        };
        hub.save_new(&dir).unwrap();
        let text = std::fs::read_to_string(dir.join("hub.json")).unwrap();
        assert!(text.contains(r#""tls": "public""#), "{text}");
        let loaded = Hub::load(&dir).unwrap();
        assert_eq!(loaded, hub);
        assert!(loaded.cloud() && loaded.trusted() && !loaded.pinned());
        assert_eq!(loaded.pin().trust(), Trust::Public);
        // A fingerprint left in a public one's file pins nothing.
        let odd = Hub {
            fingerprint: "ab".repeat(32),
            ..hub.clone()
        };
        assert!(!odd.pinned() && odd.pin().trust() == Trust::Public);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_plain_line_is_trusted_only_to_this_computer() {
        let plain = |host: &str| Hub {
            hosts: vec![host.into()],
            port: 47810,
            tls: TLS_PLAIN.into(),
            ..Hub::default()
        };
        for host in ["127.0.0.1", "localhost", "::1", "127.0.0.2"] {
            assert!(plain(host).trusted(), "{host}");
            assert_eq!(plain(host).pin().trust(), Trust::Plain);
        }
        for host in [
            "10.0.0.5",
            "hub.example.test",
            "localhost.example.test",
            "::2",
        ] {
            assert!(!plain(host).trusted(), "{host}");
        }
        // A kind of TLS this version doesn't know: not trusted, never plain.
        let unknown = Hub {
            tls: "quantum".into(),
            ..plain("127.0.0.1")
        };
        assert!(!unknown.trusted() && !unknown.cloud());
        assert_eq!(unknown.pin().trust(), Trust::Pinned);
    }

    #[test]
    fn a_plain_line_to_anywhere_else_is_refused_before_anything_goes_out() {
        // A listener here that would take the line if it went: it never sees one for another host.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        for host in ["10.0.0.5", "hub.example.test", "192.0.2.1"] {
            let refused = open(host, port, &Pin::plain(), Duration::from_millis(200)).unwrap_err();
            assert!(
                refused.to_string().contains("this computer"),
                "{host}: {refused}"
            );
        }
        listener.set_nonblocking(true).unwrap();
        assert!(listener.accept().is_err());
        // This computer itself: a plain TCP line.
        let line = open("127.0.0.1", port, &Pin::plain(), Duration::from_secs(2)).unwrap();
        assert!(matches!(line, Line::Plain(_)));
    }

    #[test]
    fn a_public_line_is_checked_by_the_system_not_by_a_pin() {
        let pin = Pin::public();
        assert_eq!(pin.trust(), Trust::Public);
        // A server that is no TLS server at all: refused, and nothing is noted as a fingerprint seen.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            let (mut tcp, _) = listener.accept().unwrap();
            let _ = tcp.write_all(b"HTTP/1.1 400 Bad Request\r\n\r\n");
        });
        assert!(open("127.0.0.1", port, &pin, Duration::from_secs(2)).is_err());
        assert_eq!(pin.seen(), None);
    }

    #[test]
    fn https_s_own_port_is_left_out_of_the_host_line() {
        assert_eq!(authority("hub.example.test", 443), "hub.example.test");
        assert_eq!(
            authority("hub.example.test", 47801),
            "hub.example.test:47801"
        );
        assert_eq!(authority("::1", 443), "[::1]");
    }

    #[test]
    fn a_proxy_s_answer_in_chunks_and_a_text_answer_are_read() {
        let (status, body) = parse_answer(
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n7\r\n{\"a\":1,\r\n4\r\n\"b\":\r\n2\r\n2}\r\n0\r\n\r\n",
        )
        .unwrap();
        assert_eq!(
            (status, body["a"].as_i64(), body["b"].as_i64()),
            (200, Some(1), Some(2))
        );
        let (status, body) = parse_answer(
            b"HTTP/1.1 403 Forbidden\r\nContent-Type: text/plain\r\n\r\nsign-up is closed",
        )
        .unwrap();
        assert_eq!((status, body.as_str()), (403, Some("sign-up is closed")));
        let (_, body) = parse_answer(b"HTTP/1.1 204 No Content\r\n\r\n").unwrap();
        assert!(body.is_null());
    }
}

#[cfg(test)]
mod live {
    #[test]
    #[ignore = "needs a hub: ONDAERO_TEST_HOST"]
    fn a_real_hub_answers() {
        let host = std::env::var("ONDAERO_TEST_HOST").unwrap();
        let pin = super::Pin::new(None);
        let answer = super::request(
            &host,
            super::PORT,
            &pin,
            "GET",
            "/v1/info",
            None,
            None,
            std::time::Duration::from_secs(5),
        );
        println!("{answer:?} seen={:?}", pin.seen().map(|s| s.len()));
        answer.unwrap();
    }
}
