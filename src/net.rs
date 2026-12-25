//! TCP connections, with TLS by rustls. Plain text is accepted only for this computer itself.

use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, ServerName};
use rustls::{ClientConfig, ClientConnection, RootCertStore, StreamOwned};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

const TIMEOUT: Duration = Duration::from_secs(60);
/// Longest line a server may send.
const MAX_LINE: u64 = 1 << 20;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Security {
    Tls,
    StartTls,
    Plain,
}

enum Raw {
    Plain(TcpStream),
    Tls(Box<StreamOwned<ClientConnection, TcpStream>>),
}

impl Read for Raw {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            Raw::Plain(s) => s.read(buf),
            Raw::Tls(s) => s.read(buf),
        }
    }
}

pub struct Conn {
    stream: BufReader<Raw>,
    host: String,
}

pub fn local(host: &str) -> bool {
    matches!(host, "localhost" | "127.0.0.1" | "::1")
}

fn tls(host: &str, tcp: TcpStream) -> io::Result<Raw> {
    static CONFIG: OnceLock<Arc<ClientConfig>> = OnceLock::new();
    let config = CONFIG.get_or_init(|| {
        let mut roots = RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
        // For a mail server of one's own with a private certificate authority.
        if let Some(path) = std::env::var_os("RMAIL_CA_FILE") {
            match CertificateDer::pem_file_iter(&path) {
                Ok(certs) => drop(roots.add_parsable_certificates(certs.flatten())),
                Err(e) => eprintln!("rmail: RMAIL_CA_FILE: {e}"),
            }
        }
        // ring is deprecated for lacking post-quantum key exchange, but it is what builds for ARMv6.
        #[allow(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let config = ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .expect("ring supports TLS 1.2 and 1.3")
            .with_root_certificates(roots)
            .with_no_client_auth();
        Arc::new(config)
    });
    let name = ServerName::try_from(host.to_string()).map_err(|_| io::Error::other("nama server tidak sah"))?;
    let session = ClientConnection::new(config.clone(), name).map_err(io::Error::other)?;
    Ok(Raw::Tls(Box::new(StreamOwned::new(session, tcp))))
}

impl Conn {
    pub fn open(host: &str, port: u16, security: Security) -> io::Result<Self> {
        if security == Security::Plain && !local(host) {
            return Err(io::Error::other("sambungan tanpa enkripsi ditolak / unencrypted connection refused"));
        }
        Self::dial(host, port, security)
    }

    /// An unencrypted connection on which only STARTTLS (and EHLO) may be sent before
    /// [`Conn::upgrade`].
    pub fn open_for_starttls(host: &str, port: u16) -> io::Result<Self> {
        Self::dial(host, port, Security::StartTls)
    }

    fn dial(host: &str, port: u16, security: Security) -> io::Result<Self> {
        let mut last = io::Error::other(format!("{host}: alamat tidak ditemukan / address not found"));
        let unknown = |e| io::Error::other(format!("Server tidak ditemukan / server not found: {host} ({e})"));
        for addr in (host, port).to_socket_addrs().map_err(unknown)? {
            match TcpStream::connect_timeout(&addr, Duration::from_secs(20)) {
                Ok(tcp) => {
                    tcp.set_read_timeout(Some(TIMEOUT))?;
                    tcp.set_write_timeout(Some(TIMEOUT))?;
                    let raw = if security == Security::Tls { tls(host, tcp)? } else { Raw::Plain(tcp) };
                    return Ok(Conn { stream: BufReader::new(raw), host: host.to_string() });
                }
                Err(e) => last = io::Error::new(e.kind(), format!("{host}:{port}: {e}")),
            }
        }
        Err(last)
    }

    /// Switches an open connection to TLS after the server agreed to STARTTLS.
    pub fn upgrade(self) -> io::Result<Self> {
        // Anything already buffered was sent before encryption and could have been injected.
        if !self.stream.buffer().is_empty() {
            return Err(io::Error::other("data tak terduga sebelum TLS / unexpected data before TLS"));
        }
        let Raw::Plain(tcp) = self.stream.into_inner() else { return Err(io::Error::other("TLS sudah aktif")) };
        Ok(Conn { stream: BufReader::new(tls(&self.host, tcp)?), host: self.host })
    }

    /// One line including its CR LF.
    pub fn line(&mut self) -> io::Result<Vec<u8>> {
        let mut line = Vec::new();
        (&mut self.stream).take(MAX_LINE).read_until(b'\n', &mut line)?;
        if !line.ends_with(b"\n") {
            return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "sambungan terputus / connection lost"));
        }
        Ok(line)
    }

    /// Appends exactly `n` bytes to `into`.
    pub fn exact(&mut self, n: usize, into: &mut Vec<u8>) -> io::Result<()> {
        let got = (&mut self.stream).take(n as u64).read_to_end(into)?;
        if got != n {
            return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "sambungan terputus / connection lost"));
        }
        Ok(())
    }

    pub fn send(&mut self, data: &[u8]) -> io::Result<()> {
        match self.stream.get_mut() {
            Raw::Plain(s) => s.write_all(data).and_then(|_| s.flush()),
            Raw::Tls(s) => s.write_all(data).and_then(|_| s.flush()),
        }
    }
}
