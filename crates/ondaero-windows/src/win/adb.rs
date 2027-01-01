// SPDX-License-Identifier: GPL-3.0-or-later

//! What adb's server on this computer knows of the phones, asked on its own line (127.0.0.1) as adb.exe asks it: a
//! number of bytes in four hex digits, then the question; "OKAY", then the answer the same way. No program is started
//! to ask: adb.exe is run only to start the server, and no more often than START_AGAIN.

use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpStream};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

const PORT: u16 = 5037;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// How long the server is waited for: to take a line, and to say something on it.
const LINE: Duration = Duration::from_millis(500);
const ANSWER: Duration = Duration::from_secs(5);
/// A phone on the network is waited for longer.
const CONNECT: Duration = Duration::from_secs(15);
/// How long adb.exe is waited for as it starts its server.
const START: Duration = Duration::from_secs(10);
const START_AGAIN: Duration = Duration::from_secs(60);
/// No answer asked for here is longer.
const MOST: u64 = 1 << 20;

/// A phone ready to be asked.
#[derive(Debug, Clone, PartialEq)]
pub struct Phone {
    pub serial: String,
    pub model: String,
}

/// adb's server, running.
#[derive(Debug, Clone, Copy)]
pub struct Server {
    port: u16,
}

impl Server {
    /// The server on this computer, started if adb is here and it is not running.
    pub fn here() -> Option<Self> {
        // A test never reaches for the person's phone.
        if cfg!(test) {
            return None;
        }
        let server = Self {
            port: std::env::var("ANDROID_ADB_SERVER_PORT")
                .ok()
                .and_then(|port| port.trim().parse().ok())
                .unwrap_or(PORT),
        };
        if server.answers() {
            return Some(server);
        }
        static TRIED: Mutex<Option<Instant>> = Mutex::new(None);
        let mut tried = TRIED.lock().ok()?;
        // Another thread may have started it while this one waited.
        if server.answers() {
            return Some(server);
        }
        if tried.is_some_and(|at| at.elapsed() < START_AGAIN) {
            return None;
        }
        let started = find().is_some_and(|adb| start(&adb));
        *tried = Some(Instant::now());
        (started && server.answers()).then_some(server)
    }

    fn answers(self) -> bool {
        self.ask("host:version", ANSWER).is_some()
    }

    fn line(self, wait: Duration) -> Option<TcpStream> {
        let line =
            TcpStream::connect_timeout(&(Ipv4Addr::LOCALHOST, self.port).into(), LINE).ok()?;
        line.set_read_timeout(Some(wait)).ok()?;
        line.set_write_timeout(Some(ANSWER)).ok()?;
        Some(line)
    }

    fn ask(self, question: &str, wait: Duration) -> Option<String> {
        let mut line = self.line(wait)?;
        say(&mut line, question)?;
        let mut length = [0u8; 4];
        line.read_exact(&mut length).ok()?;
        let length = u64::from_str_radix(std::str::from_utf8(&length).ok()?, 16).ok()?;
        let mut answer = Vec::new();
        line.take(length).read_to_end(&mut answer).ok()?;
        (answer.len() as u64 == length).then(|| String::from_utf8_lossy(&answer).into_owned())
    }

    /// The phones ready to be asked; none when the server does not say.
    pub fn phones(self) -> Option<Vec<Phone>> {
        Some(listed(&self.ask("host:devices-l", ANSWER)?))
    }

    /// Phones paired before and seen on the network now (their wireless debugging on): connected.
    pub fn reconnect(self) {
        let Some(seen) = self.ask("host:mdns:services", ANSWER) else {
            return;
        };
        for address in addresses(&seen) {
            let _ = self.ask(&format!("host:connect:{address}"), CONNECT);
        }
    }

    /// What `command` says on the phone, as it says it: a line that ends with the command, or is silent for `wait`.
    pub fn shell(self, serial: &str, command: &str, wait: Duration) -> Option<TcpStream> {
        let mut line = self.line(wait)?;
        say(&mut line, &format!("host:transport:{serial}"))?;
        say(&mut line, &format!("shell:{command}"))?;
        Some(line)
    }

    /// All that `command` says on the phone; none if it took too long.
    pub fn run(self, serial: &str, command: &str) -> Option<String> {
        let mut said = Vec::new();
        self.shell(serial, command, ANSWER)?
            .take(MOST)
            .read_to_end(&mut said)
            .ok()?;
        Some(String::from_utf8_lossy(&said).into_owned())
    }
}

/// `question` asked; none unless the server says it is fine.
fn say(line: &mut TcpStream, question: &str) -> Option<()> {
    line.write_all(format!("{:04x}{question}", question.len()).as_bytes())
        .ok()?;
    let mut status = [0u8; 4];
    line.read_exact(&mut status).ok()?;
    (&status == b"OKAY").then_some(())
}

/// "R5CT10 device product:b0q model:SM_S908B device:b0q transport_id:3": those ready, by serial and model.
fn listed(list: &str) -> Vec<Phone> {
    list.lines()
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let (Some(serial), Some("device")) = (parts.next(), parts.next()) else {
                return None;
            };
            Some(Phone {
                serial: serial.to_owned(),
                model: parts
                    .find_map(|part| part.strip_prefix("model:"))
                    .map(|model| model.replace('_', " "))
                    .unwrap_or_else(|| "Android".to_owned()),
            })
        })
        .collect()
}

/// The addresses of the phones ready to connect, of what is seen on the network.
fn addresses(seen: &str) -> Vec<&str> {
    seen.lines()
        .filter(|line| line.contains("_adb-tls-connect"))
        .filter_map(|line| {
            line.split_whitespace().find(|part| {
                part.rsplit_once(':')
                    .is_some_and(|(host, port)| host.contains('.') && port.parse::<u16>().is_ok())
            })
        })
        .collect()
}

/// scrcpy's adb (or one on PATH): phones with USB or wireless debugging on tell their battery through it.
fn find() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) {
            let adb = dir.join("adb.exe");
            if adb.is_file() {
                return Some(adb);
            }
        }
    }
    let local = PathBuf::from(std::env::var_os("LOCALAPPDATA")?);
    let packages = local.join("Microsoft").join("WinGet").join("Packages");
    for package in std::fs::read_dir(packages).ok()?.flatten() {
        if !package
            .file_name()
            .to_string_lossy()
            .starts_with("Genymobile.scrcpy")
        {
            continue;
        }
        for inner in std::fs::read_dir(package.path())
            .into_iter()
            .flatten()
            .flatten()
        {
            let adb = inner.path().join("adb.exe");
            if adb.is_file() {
                return Some(adb);
            }
        }
    }
    let scoop = PathBuf::from(std::env::var_os("USERPROFILE")?)
        .join("scoop")
        .join("apps")
        .join("scrcpy")
        .join("current")
        .join("adb.exe");
    scoop.is_file().then_some(scoop)
}

/// adb's server started; whether it says it was.
fn start(adb: &Path) -> bool {
    let Ok(mut child) = Command::new(adb)
        .arg("start-server")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
    else {
        return false;
    };
    let until = Instant::now() + START;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.success(),
            Ok(None) if Instant::now() < until => thread::sleep(Duration::from_millis(50)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::sync::Arc;

    /// A server that says `answer` of what it is asked (none: it refuses), and what it was asked.
    pub fn told(
        answer: impl Fn(&str) -> Option<String> + Send + 'static,
    ) -> (Server, Arc<Mutex<Vec<String>>>) {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let asked = Arc::new(Mutex::new(Vec::new()));
        let seen = asked.clone();
        thread::spawn(move || {
            for mut line in listener.incoming().flatten() {
                while let Some(question) = question(&mut line) {
                    seen.lock().unwrap().push(question.clone());
                    let Some(said) = answer(&question) else {
                        let _ = line.write_all(b"FAIL0004gone");
                        break;
                    };
                    let _ = line.write_all(b"OKAY");
                    if question.starts_with("host:transport:") {
                        continue;
                    }
                    if question.starts_with("host:") {
                        let _ = line.write_all(format!("{:04x}", said.len()).as_bytes());
                    }
                    let _ = line.write_all(said.as_bytes());
                    break;
                }
            }
        });
        (Server { port }, asked)
    }

    fn question(line: &mut TcpStream) -> Option<String> {
        let mut length = [0u8; 4];
        line.read_exact(&mut length).ok()?;
        let length = usize::from_str_radix(std::str::from_utf8(&length).ok()?, 16).ok()?;
        let mut question = vec![0u8; length];
        line.read_exact(&mut question).ok()?;
        String::from_utf8(question).ok()
    }

    #[test]
    fn the_server_is_asked_as_adb_asks_it() {
        let (server, asked) = told(|question| match question {
            "host:devices-l" => Some(
                "R5CT\tdevice product:b0q model:SM_S908B device:b0q transport_id:3\n\
                 192.168.1.5:41234 unauthorized transport_id:4\n\
                 emulator-5554 offline\n\
                 AB12 device\n"
                    .into(),
            ),
            "host:transport:R5CT" => Some(String::new()),
            "shell:getprop ro.serialno" => Some("R5CT\r\n".into()),
            _ => None,
        });
        let phones = server.phones().unwrap();
        let said: Vec<_> = phones
            .iter()
            .map(|phone| (phone.serial.as_str(), phone.model.as_str()))
            .collect();
        assert_eq!(said, [("R5CT", "SM S908B"), ("AB12", "Android")]);
        assert_eq!(
            server.run("R5CT", "getprop ro.serialno").as_deref(),
            Some("R5CT\r\n")
        );
        // A phone gone meanwhile, and a question the server does not know.
        assert_eq!(server.run("AB12", "getprop ro.serialno"), None);
        assert!(!server.answers());
        assert_eq!(asked.lock().unwrap()[1], "host:transport:R5CT");
    }

    #[test]
    fn a_phone_seen_on_the_network_is_connected() {
        let (server, asked) = told(|question| match question {
            "host:mdns:services" => Some(
                "adb-R5CT-x\t_adb-tls-connect._tcp\t192.168.1.5:41234\n\
                 adb-R5CT-x\t_adb-tls-pairing._tcp\t192.168.1.5:40000\n\
                 adb-odd\t_adb-tls-connect._tcp\tnowhere\n"
                    .into(),
            ),
            _ => Some("connected".into()),
        });
        server.reconnect();
        assert_eq!(
            *asked.lock().unwrap(),
            ["host:mdns:services", "host:connect:192.168.1.5:41234"]
        );
    }

    #[test]
    fn what_is_not_adb_on_that_port_says_nothing() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let server = Server {
            port: listener.local_addr().unwrap().port(),
        };
        thread::spawn(move || {
            for mut line in listener.incoming().flatten() {
                let _ = line.write_all(b"HTTP/1.1 400 Bad Request\r\n\r\n");
            }
        });
        assert!(!server.answers());
        assert_eq!(server.phones(), None);
        // Nobody there at all.
        let free = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = free.local_addr().unwrap().port();
        drop(free);
        assert!(!Server { port }.answers());
    }

    /// Only asks; starts and connects nothing.
    #[test]
    #[ignore = "asks this computer's own adb server"]
    fn the_real_server_answers() {
        let server = Server { port: PORT };
        assert!(server.answers());
        println!("phones ready: {}", server.phones().unwrap().len());
        assert!(server.ask("host:mdns:services", ANSWER).is_some());
    }
}
