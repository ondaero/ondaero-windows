// SPDX-License-Identifier: GPL-3.0-or-later

//! Ondaero Hub over TLS (docs/protocol.md in ondaero-hub): the hub makes its own certificate, and this computer pins
//! its SHA-256 instead of asking a certificate authority. The pin comes from joining (the proof binds the code to
//! the certificate seen), or, moving from the first version, from the first line this computer's own token opened.

use std::io::{self, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::CryptoProvider;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{ClientConfig, ClientConnection, DigitallySignedStruct, SignatureScheme, StreamOwned};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The hub's TLS port.
pub const PORT: u16 = 47801;

/// Checks the hub's certificate against the pinned fingerprint; with none (only while moving over or joining), notes
/// the one it saw.
#[derive(Debug)]
pub struct Pin {
    expected: Option<String>,
    seen: Mutex<Option<String>>,
    provider: Arc<CryptoProvider>,
}

impl Pin {
    pub fn new(expected: Option<&str>) -> Arc<Self> {
        Arc::new(Self {
            expected: expected
                .filter(|text| !text.is_empty())
                .map(str::to_ascii_lowercase),
            seen: Mutex::new(None),
            // ring, not aws-lc-rs: no cmake or NASM to build, and the hub's own key exchange is classical anyway.
            #[allow(deprecated)]
            provider: Arc::new(rustls::crypto::ring::default_provider()),
        })
    }

    /// The fingerprint of the certificate the last line showed.
    pub fn seen(&self) -> Option<String> {
        self.seen.lock().ok().and_then(|seen| seen.clone())
    }
}

impl ServerCertVerifier for Pin {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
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

/// A TLS line to the hub.
pub type Line = StreamOwned<ClientConnection, TcpStream>;

fn other(error: impl std::fmt::Display) -> io::Error {
    io::Error::other(error.to_string())
}

/// A line to the hub at `host`, its certificate checked by `pin` before anything is said.
pub fn open(host: &str, port: u16, pin: &Arc<Pin>, timeout: Duration) -> io::Result<Line> {
    let at = (host, port)
        .to_socket_addrs()?
        .next()
        .ok_or_else(|| other("no address"))?;
    let tcp = TcpStream::connect_timeout(&at, timeout)?;
    tcp.set_read_timeout(Some(Duration::from_secs(10)))?;
    tcp.set_write_timeout(Some(Duration::from_secs(30)))?;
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
    Ok(line)
}

/// "host:port" for a request's Host line (an IPv6 host in brackets).
pub fn authority(host: &str, port: u16) -> String {
    if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

/// One request and its answer: the status and the body as JSON (null if it is not JSON).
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
    line.sock.set_read_timeout(Some(wait))?;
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

fn parse_answer(answer: &[u8]) -> Option<(u16, Value)> {
    let text = String::from_utf8_lossy(answer);
    let (head, body) = text.split_once("\r\n\r\n")?;
    let status = head.split(' ').nth(1)?.parse().ok()?;
    Some((
        status,
        serde_json::from_str(body.trim()).unwrap_or(Value::Null),
    ))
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
/// yet.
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
}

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
        std::fs::write(
            dir.join("hub.json"),
            serde_json::to_string_pretty(self).map_err(other)?,
        )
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
        !self.fingerprint.is_empty()
    }

    pub fn pin(&self) -> Arc<Pin> {
        Pin::new(self.pinned().then_some(self.fingerprint.as_str()))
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
