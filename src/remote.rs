//! What a message points at outside itself: pictures on the internet, fetched only when the
//! reader asks for them, and links, opened in the browser.

use std::io;
use std::net::{IpAddr, Ipv4Addr, ToSocketAddrs};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

/// Largest picture file that is downloaded.
pub const MAX_PICTURE: u64 = 2 << 20;
const REDIRECTS: usize = 4;

/// An address of this computer or of the local network. A message must not make the reader's
/// computer send requests there (to a router, for example).
fn private(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(a) => {
            let o = a.octets();
            a.is_private()
                || a.is_loopback()
                || a.is_link_local()
                || a.is_broadcast()
                || a.is_multicast()
                || o[0] == 0
                || (o[0] == 100 && (64..128).contains(&o[1]))
        }
        IpAddr::V6(a) => match a.to_ipv4_mapped() {
            Some(v4) => private(IpAddr::V4(v4)),
            None => {
                let first = a.segments()[0];
                a.is_loopback() || a.is_unspecified() || a.is_multicast() || first & 0xfe00 == 0xfc00 || first & 0xffc0 == 0xfe80
            }
        },
    }
}

/// The host and port of a web address.
fn server(uri: &ureq::http::Uri) -> Option<(String, u16)> {
    let port = match uri.scheme_str()? {
        "https" => 443,
        "http" => 80,
        _ => return None,
    };
    let host = uri.host()?.trim_start_matches('[').trim_end_matches(']');
    Some((host.to_string(), uri.port_u16().unwrap_or(port)))
}

fn public(uri: &ureq::http::Uri) -> bool {
    let Some((host, port)) = server(uri) else { return false };
    if host.parse::<Ipv4Addr>().is_err() && host.ends_with(|c: char| c.is_ascii_digit()) {
        return false; // Numbers in other notations, such as 127.1.
    }
    (host.as_str(), port).to_socket_addrs().is_ok_and(|mut all| {
        let mut any = false;
        all.all(|a| {
            any = true;
            !private(a.ip())
        }) && any
    })
}

fn agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        // ring is deprecated for lacking post-quantum key exchange, but it is what builds for ARMv6.
        #[allow(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let tls = ureq::tls::TlsConfig::builder()
            .provider(ureq::tls::TlsProvider::Rustls)
            .unversioned_rustls_crypto_provider(provider)
            .build();
        ureq::Agent::config_builder()
            .tls_config(tls)
            .max_redirects(0)
            .max_redirects_will_error(false)
            .timeout_global(Some(Duration::from_secs(30)))
            .build()
            .into()
    })
}

fn get(address: &str, allowed: fn(&ureq::http::Uri) -> bool) -> io::Result<Vec<u8>> {
    let mut uri: ureq::http::Uri = address.parse().map_err(io::Error::other)?;
    for _ in 0..=REDIRECTS {
        if !allowed(&uri) {
            return Err(io::Error::other("alamat gambar ditolak / picture address refused"));
        }
        // No cookies, no referrer and nothing that says which program or computer asks.
        let mut reply = agent().get(uri.clone()).header("User-Agent", "Mozilla/5.0").call().map_err(io::Error::other)?;
        if reply.status().is_redirection() {
            let to = reply.headers().get("location").and_then(|v| v.to_str().ok()).ok_or_else(|| io::Error::other("redirect"))?;
            uri = url::Url::parse(&uri.to_string())
                .and_then(|base| base.join(to))
                .map_err(io::Error::other)?
                .as_str()
                .parse()
                .map_err(io::Error::other)?;
            continue;
        }
        if !reply.status().is_success() {
            return Err(io::Error::other(reply.status().to_string()));
        }
        return reply.body_mut().with_config().limit(MAX_PICTURE).read_to_vec().map_err(io::Error::other);
    }
    Err(io::Error::other("terlalu banyak pengalihan / too many redirects"))
}

/// Downloads one picture of a message.
pub fn picture(address: &str) -> io::Result<Vec<u8>> {
    get(address, public)
}

/// Starts the browser on a web address. The program is given the address as one argument, never
/// through a shell.
pub fn browse(address: &str) -> io::Result<()> {
    let lower = address.to_ascii_lowercase();
    if !(lower.starts_with("https://") || lower.starts_with("http://")) || address.chars().any(char::is_control) {
        return Err(io::Error::other("alamat tidak sah / bad address"));
    }
    let mut last = io::Error::other("peramban tidak ditemukan / no browser found");
    for program in ["rbrowse", "xdg-open"] {
        match std::process::Command::new(program).arg(address).spawn() {
            Ok(mut child) => {
                // Collect it when it closes.
                std::thread::spawn(move || child.wait());
                return Ok(());
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => last = e,
        }
    }
    Err(last)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    #[test]
    fn local_addresses_are_refused() {
        for a in [
            "http://127.0.0.1/a.png",
            "http://127.1/a.png",
            "http://2130706433/a.png",
            "http://192.168.1.1/a.png",
            "http://10.0.0.1:8080/a.png",
            "http://169.254.169.254/a",
            "http://100.64.0.1/a",
            "http://[::1]/a.png",
            "http://[fe80::1]/a",
            "http://[::ffff:192.168.0.1]/a",
            "http://localhost/a.png",
            "ftp://example.com/a.png",
            "file:///etc/passwd",
        ] {
            assert!(picture(a).is_err(), "{a}");
            assert!(!a.parse().is_ok_and(|u| public(&u)), "{a}");
        }
        assert!(public(&"https://8.8.8.8/a.png".parse().unwrap()));
        assert!(browse("file:///etc/passwd").is_err());
    }

    #[test]
    fn follows_redirects_and_limits_size() {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", server.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in server.incoming().take(3) {
                let mut stream = stream.unwrap();
                let mut ask = [0; 1024];
                let n = stream.read(&mut ask).unwrap();
                let ask = String::from_utf8_lossy(&ask[..n]);
                let reply = if ask.starts_with("GET /a ") {
                    "HTTP/1.1 302 Found\r\nLocation: /b\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string()
                } else if ask.starts_with("GET /b ") {
                    "HTTP/1.1 200 OK\r\nContent-Length: 3\r\nConnection: close\r\n\r\nPNG".to_string()
                } else {
                    let size = MAX_PICTURE as usize + 1;
                    format!("HTTP/1.1 200 OK\r\nContent-Length: {size}\r\nConnection: close\r\n\r\n{}", "x".repeat(size))
                };
                let _ = stream.write_all(reply.as_bytes());
            }
        });
        assert_eq!(get(&format!("{base}/a"), |_| true).unwrap(), b"PNG");
        assert!(get(&format!("{base}/big"), |_| true).is_err());
    }
}
