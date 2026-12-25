//! Sending one message by SMTP with authentication.

use crate::net::{Conn, Security};
use std::io;

/// One reply, which can have several lines: its code and its text.
fn reply(conn: &mut Conn) -> io::Result<(u16, String)> {
    let mut text = String::new();
    loop {
        let line = conn.line()?;
        let line = String::from_utf8_lossy(&line);
        let line = line.trim_end();
        let code = line.get(..3).and_then(|c| c.parse().ok()).ok_or_else(|| io::Error::other("balasan SMTP tidak sah"))?;
        text.push_str(line.get(4..).unwrap_or(""));
        text.push('\n');
        if line.as_bytes().get(3) != Some(&b'-') {
            return Ok((code, text));
        }
        if text.len() > 1 << 16 {
            return Err(io::Error::other("balasan SMTP terlalu panjang"));
        }
    }
}

fn expect(conn: &mut Conn, command: &str, want: u16) -> io::Result<String> {
    if !command.is_empty() {
        conn.send(format!("{command}\r\n").as_bytes())?;
    }
    let (code, text) = reply(conn)?;
    if code / 100 != want / 100 {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, format!("{code} {}", text.trim())));
    }
    Ok(text)
}

fn base64(data: &[u8]) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let n = chunk.iter().enumerate().fold(0u32, |n, (i, &b)| n | u32::from(b) << (16 - 8 * i));
        for i in 0..4 {
            out.push(if i <= chunk.len() { ABC[(n >> (18 - 6 * i)) as usize & 63] as char } else { '=' });
        }
    }
    out
}

/// Doubles dots at the start of lines and uses CR LF, as the DATA command wants.
fn stuff(message: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(message.len() + 64);
    let body = message.strip_suffix(b"\n").unwrap_or(message);
    for line in body.split(|&b| b == b'\n') {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if line.starts_with(b".") {
            out.push(b'.');
        }
        out.extend_from_slice(line);
        out.extend_from_slice(b"\r\n");
    }
    out.extend_from_slice(b".\r\n");
    out
}

pub struct Server<'a> {
    pub host: &'a str,
    pub port: u16,
    pub security: Security,
    pub user: &'a str,
    pub password: &'a str,
}

/// Addresses must have been checked: they go into commands as they are.
pub fn send(server: &Server, from: &str, to: &[String], message: &[u8]) -> io::Result<()> {
    let mut conn = match server.security {
        Security::StartTls => Conn::open_for_starttls(server.host, server.port)?,
        other => Conn::open(server.host, server.port, other)?,
    };
    expect(&mut conn, "", 220)?;
    let mut hello = expect(&mut conn, "EHLO [127.0.0.1]", 250)?;
    if server.security == Security::StartTls {
        expect(&mut conn, "STARTTLS", 220)?;
        conn = conn.upgrade()?;
        hello = expect(&mut conn, "EHLO [127.0.0.1]", 250)?;
    }
    let methods = hello
        .lines()
        .find_map(|l| l.to_ascii_uppercase().strip_prefix("AUTH ").map(str::to_string))
        .unwrap_or_default();
    if methods.split(' ').any(|m| m == "PLAIN") {
        let token = base64(format!("\0{}\0{}", server.user, server.password).as_bytes());
        expect(&mut conn, &format!("AUTH PLAIN {token}"), 235)?;
    } else if methods.split(' ').any(|m| m == "LOGIN") {
        expect(&mut conn, "AUTH LOGIN", 334)?;
        expect(&mut conn, &base64(server.user.as_bytes()), 334)?;
        expect(&mut conn, &base64(server.password.as_bytes()), 235)?;
    } else if !crate::net::local(server.host) {
        return Err(io::Error::other("server tidak menawarkan AUTH PLAIN atau LOGIN"));
    }
    expect(&mut conn, &format!("MAIL FROM:<{from}>"), 250)?;
    for address in to {
        expect(&mut conn, &format!("RCPT TO:<{address}>"), 250)?;
    }
    expect(&mut conn, "DATA", 354)?;
    conn.send(&stuff(message))?;
    expect(&mut conn, "", 250)?;
    let _ = expect(&mut conn, "QUIT", 221);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dots_and_line_ends() {
        assert_eq!(stuff(b"a\n.b\r\n..\r\n"), b"a\r\n..b\r\n...\r\n.\r\n");
        assert_eq!(base64(b"\0user\0pass"), "AHVzZXIAcGFzcw==");
    }
}
