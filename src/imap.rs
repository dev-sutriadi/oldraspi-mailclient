//! A small IMAP4rev1 client: just what a mail reader needs.

use crate::net::{Conn, Security};
use std::io;

/// Largest literal accepted from the server: the Pi 1 has little memory.
const MAX_LITERAL: usize = 30 << 20;

#[derive(Debug, PartialEq)]
pub enum Value {
    Nil,
    Atom(String),
    Text(Vec<u8>),
    List(Vec<Value>),
}

impl Value {
    pub fn atom(&self) -> Option<&str> {
        match self {
            Value::Atom(a) => Some(a),
            _ => None,
        }
    }
    pub fn string(&self) -> Option<String> {
        match self {
            Value::Atom(a) => Some(a.clone()),
            Value::Text(t) => Some(String::from_utf8_lossy(t).into_owned()),
            _ => None,
        }
    }
    pub fn number(&self) -> Option<u32> {
        self.atom()?.parse().ok()
    }
}

/// Splits one complete response (literals included) into values.
pub fn parse(data: &[u8]) -> Vec<Value> {
    let mut at = 0;
    values(data, &mut at, 0)
}

fn values(d: &[u8], at: &mut usize, depth: usize) -> Vec<Value> {
    let mut out = Vec::new();
    while *at < d.len() {
        match d[*at] {
            b' ' | b'\r' | b'\n' => *at += 1,
            b'(' if depth < 32 => {
                *at += 1;
                out.push(Value::List(values(d, at, depth + 1)));
            }
            b')' => {
                *at += 1;
                if depth > 0 {
                    return out;
                }
            }
            b'"' => {
                *at += 1;
                let mut s = Vec::new();
                while *at < d.len() && d[*at] != b'"' {
                    if d[*at] == b'\\' && *at + 1 < d.len() {
                        *at += 1;
                    }
                    s.push(d[*at]);
                    *at += 1;
                }
                *at += 1;
                out.push(Value::Text(s));
            }
            b'{' => {
                let end = d[*at..].iter().position(|&b| b == b'}').map(|p| *at + p);
                let n = end.and_then(|e| std::str::from_utf8(&d[*at + 1..e]).ok()?.parse::<usize>().ok());
                match (end, n) {
                    (Some(end), Some(n)) => {
                        let start = (end + 3).min(d.len());
                        let stop = start.saturating_add(n).min(d.len());
                        out.push(Value::Text(d[start..stop].to_vec()));
                        *at = stop;
                    }
                    _ => *at += 1,
                }
            }
            _ => {
                let start = *at;
                let mut bracket = 0;
                while *at < d.len() {
                    match d[*at] {
                        b'[' => bracket += 1,
                        b']' if bracket > 0 => bracket -= 1,
                        b' ' | b'(' | b')' | b'"' if bracket == 0 => break,
                        b'\r' | b'\n' => break,
                        _ => {}
                    }
                    *at += 1;
                }
                // A lone '(' beyond the depth limit must not loop for ever.
                if *at == start {
                    *at += 1;
                    continue;
                }
                let a = String::from_utf8_lossy(&d[start..*at]).into_owned();
                out.push(if a.eq_ignore_ascii_case("NIL") { Value::Nil } else { Value::Atom(a) });
            }
        }
    }
    out
}

/// The number of a literal that a line announces at its end.
fn literal(line: &[u8]) -> Option<usize> {
    let line = line.strip_suffix(b"\r\n")?.strip_suffix(b"}")?;
    let open = line.iter().rposition(|&b| b == b'{')?;
    std::str::from_utf8(&line[open + 1..]).ok()?.parse().ok()
}

/// Mailbox names travel in "modified UTF-7".
pub fn decode_name(name: &str) -> String {
    let mut out = String::new();
    let mut rest = name;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let Some(end) = rest[at..].find('-') else {
            rest = &rest[at..];
            break;
        };
        let code = &rest[at + 1..at + end];
        if code.is_empty() {
            out.push('&');
        } else {
            let (mut bits, mut n, mut units) = (0u32, 0, Vec::new());
            for c in code.bytes() {
                let v = match c {
                    b'A'..=b'Z' => c - b'A',
                    b'a'..=b'z' => c - b'a' + 26,
                    b'0'..=b'9' => c - b'0' + 52,
                    b'+' => 62,
                    _ => 63,
                };
                bits = (bits << 6) | u32::from(v);
                n += 6;
                if n >= 16 {
                    n -= 16;
                    units.push((bits >> n) as u16);
                }
            }
            out.extend(char::decode_utf16(units).map(|c| c.unwrap_or('?')));
        }
        rest = &rest[at + end + 1..];
    }
    out.push_str(rest);
    out
}

#[derive(Clone, Debug, PartialEq)]
pub struct Folder {
    /// Name as the server knows it.
    pub raw: String,
    pub name: String,
    pub role: Role,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Role {
    Inbox,
    Drafts,
    Sent,
    Junk,
    Trash,
    Other,
}

fn role(name: &str, flags: &[Value]) -> Role {
    let has = |f: &str| flags.iter().any(|v| v.atom().is_some_and(|a| a.eq_ignore_ascii_case(f)));
    let leaf = name.rsplit(['/', '.']).next().unwrap_or(name).to_ascii_lowercase();
    if name.eq_ignore_ascii_case("INBOX") {
        Role::Inbox
    } else if has("\\Sent") || matches!(leaf.as_str(), "sent" | "sent items" | "sent messages") {
        Role::Sent
    } else if has("\\Trash") || matches!(leaf.as_str(), "trash" | "deleted items" | "deleted messages") {
        Role::Trash
    } else if has("\\Drafts") || leaf == "drafts" {
        Role::Drafts
    } else if has("\\Junk") || matches!(leaf.as_str(), "junk" | "spam") {
        Role::Junk
    } else {
        Role::Other
    }
}

/// One line of the message list.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Summary {
    pub uid: u32,
    pub seen: bool,
    pub answered: bool,
    pub size: u32,
    /// The From, To, Subject and Date header fields.
    pub header: Vec<u8>,
}

pub struct Imap {
    conn: Conn,
    tag: u32,
    capabilities: Vec<String>,
}

fn bad(text: impl Into<String>) -> io::Error {
    io::Error::other(text.into())
}

/// A quoted string, for names without control or non-ASCII characters.
pub fn quote(s: &str) -> io::Result<String> {
    if s.bytes().any(|b| !(0x20..0x7f).contains(&b)) {
        return Err(bad("karakter tidak sah / invalid character"));
    }
    Ok(format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\"")))
}

impl Imap {
    pub fn connect(host: &str, port: u16, security: Security) -> io::Result<Self> {
        let mut conn = if security == Security::StartTls {
            Conn::open_for_starttls(host, port)?
        } else {
            Conn::open(host, port, security)?
        };
        let greeting = conn.line()?;
        if !greeting.starts_with(b"* OK") {
            return Err(bad(String::from_utf8_lossy(&greeting).trim().to_string()));
        }
        let mut imap = Imap { conn, tag: 0, capabilities: Vec::new() };
        if security == Security::StartTls {
            imap.run("STARTTLS")?;
            imap.conn = imap.conn.upgrade()?;
        }
        Ok(imap)
    }

    /// Reads one response, joining the lines around literals.
    fn response(&mut self) -> io::Result<Vec<u8>> {
        let mut data = self.conn.line()?;
        let mut last = data.len();
        while let Some(n) = literal(&data[data.len() - last..]) {
            if n > MAX_LITERAL || data.len().saturating_add(n) > MAX_LITERAL {
                return Err(bad("pesan terlalu besar untuk Pi ini / message too large"));
            }
            self.conn.exact(n, &mut data)?;
            let line = self.conn.line()?;
            last = line.len();
            data.extend_from_slice(&line);
        }
        Ok(data)
    }

    /// Sends a command; `literals` are sent one by one when the server asks for them, each
    /// followed by the text that comes after it.
    fn command(&mut self, text: &str, literals: &[(&[u8], &str)]) -> io::Result<Vec<Vec<Value>>> {
        self.tag += 1;
        let tag = format!("A{}", self.tag);
        let mut first = format!("{tag} {text}");
        if let Some((data, _)) = literals.first() {
            first += &format!("{{{}}}", data.len());
        }
        first += "\r\n";
        self.conn.send(first.as_bytes())?;
        let mut next = 0;
        let mut untagged = Vec::new();
        loop {
            let data = self.response()?;
            if data.starts_with(b"+") && next < literals.len() {
                let (bytes, after) = literals[next];
                next += 1;
                let mut out = bytes.to_vec();
                out.extend_from_slice(after.as_bytes());
                if let Some((more, _)) = literals.get(next) {
                    out.extend_from_slice(format!("{{{}}}", more.len()).as_bytes());
                }
                out.extend_from_slice(b"\r\n");
                self.conn.send(&out)?;
            } else if let Some(rest) = data.strip_prefix(b"* ") {
                untagged.push(parse(rest));
            } else if let Some(rest) = data.strip_prefix(tag.as_bytes()) {
                let rest = String::from_utf8_lossy(rest).trim().to_string();
                return match rest.split(' ').next() {
                    Some("OK") => Ok(untagged),
                    _ => Err(io::Error::new(io::ErrorKind::PermissionDenied, rest)),
                };
            }
        }
    }

    fn run(&mut self, text: &str) -> io::Result<Vec<Vec<Value>>> {
        self.command(text, &[])
    }

    pub fn login(&mut self, user: &str, password: &str) -> io::Result<()> {
        let denied = |e: io::Error| match e.kind() {
            io::ErrorKind::PermissionDenied => {
                let text = format!("Nama pengguna atau kata sandi ditolak / wrong user name or password ({e})");
                io::Error::new(io::ErrorKind::PermissionDenied, text)
            }
            _ => e,
        };
        self.command("LOGIN ", &[(user.as_bytes(), " "), (password.as_bytes(), "")]).map_err(denied)?;
        for r in self.run("CAPABILITY")? {
            if r.first().and_then(Value::atom) == Some("CAPABILITY") {
                self.capabilities = r.iter().filter_map(Value::atom).map(str::to_ascii_uppercase).collect();
            }
        }
        Ok(())
    }

    fn can(&self, what: &str) -> bool {
        self.capabilities.iter().any(|c| c == what)
    }

    pub fn folders(&mut self) -> io::Result<Vec<Folder>> {
        let mut out = Vec::new();
        for r in self.run("LIST \"\" \"*\"")? {
            let [Value::Atom(kind), Value::List(flags), _, name] = &r[..] else { continue };
            let Some(raw) = name.string() else { continue };
            let skip = flags.iter().any(|f| f.atom().is_some_and(|a| a.eq_ignore_ascii_case("\\Noselect")));
            if !kind.eq_ignore_ascii_case("LIST") || skip {
                continue;
            }
            let name = decode_name(&raw);
            out.push(Folder { role: role(&name, flags), raw, name });
        }
        // The usual folders first, in the order of a classic mail program.
        out.sort_by_key(|f| {
            let rank = match f.role {
                Role::Inbox => 0,
                Role::Drafts => 1,
                Role::Sent => 2,
                Role::Junk => 3,
                Role::Trash => 4,
                Role::Other => 5,
            };
            (rank, f.name.to_lowercase())
        });
        Ok(out)
    }

    /// Opens a folder and answers how many messages it has.
    pub fn select(&mut self, folder: &str) -> io::Result<u32> {
        let replies = self.run(&format!("SELECT {}", quote(folder)?))?;
        Ok(replies
            .iter()
            .find(|r| r.get(1).and_then(Value::atom) == Some("EXISTS"))
            .and_then(|r| r[0].number())
            .unwrap_or(0))
    }

    /// The messages with sequence numbers `first..=last`, newest first.
    pub fn list(&mut self, first: u32, last: u32) -> io::Result<Vec<Summary>> {
        if first == 0 || last < first {
            return Ok(Vec::new());
        }
        let replies = self.run(&format!(
            "FETCH {first}:{last} (UID FLAGS RFC822.SIZE BODY.PEEK[HEADER.FIELDS (FROM TO SUBJECT DATE)])"
        ))?;
        let mut out: Vec<Summary> = replies.iter().filter_map(|r| summary(r)).collect();
        out.reverse();
        Ok(out)
    }

    /// The whole message.
    pub fn fetch(&mut self, uid: u32) -> io::Result<Vec<u8>> {
        for r in self.run(&format!("UID FETCH {uid} (BODY.PEEK[])"))? {
            let Some(Value::List(items)) = r.get(2) else { continue };
            for pair in items.chunks(2) {
                if let [Value::Atom(k), Value::Text(v)] = pair {
                    if k.eq_ignore_ascii_case("BODY[]") {
                        return Ok(v.clone());
                    }
                }
            }
        }
        Err(bad("pesan sudah tidak ada / the message is gone"))
    }

    pub fn flag(&mut self, uid: u32, flag: &str, set: bool) -> io::Result<()> {
        let sign = if set { '+' } else { '-' };
        self.run(&format!("UID STORE {uid} {sign}FLAGS.SILENT ({flag})")).map(drop)
    }

    /// Moves a message to the trash folder, or removes it for good when there is none to move to.
    pub fn delete(&mut self, uid: u32, trash: Option<&str>) -> io::Result<()> {
        if let Some(trash) = trash {
            let trash = quote(trash)?;
            if self.can("MOVE") {
                return self.run(&format!("UID MOVE {uid} {trash}")).map(drop);
            }
            self.run(&format!("UID COPY {uid} {trash}"))?;
        }
        self.flag(uid, "\\Deleted", true)?;
        // Without UIDPLUS a plain EXPUNGE could remove messages that other programs marked,
        // so the message then only stays marked as deleted.
        if self.can("UIDPLUS") {
            self.run(&format!("UID EXPUNGE {uid}"))?;
        }
        Ok(())
    }

    pub fn append(&mut self, folder: &str, message: &[u8]) -> io::Result<()> {
        self.command(&format!("APPEND {} (\\Seen) ", quote(folder)?), &[(message, "")]).map(drop)
    }

    pub fn logout(&mut self) {
        let _ = self.run("LOGOUT");
    }
}

fn summary(r: &[Value]) -> Option<Summary> {
    let (Some("FETCH"), Some(Value::List(items))) = (r.get(1).and_then(Value::atom), r.get(2)) else {
        return None;
    };
    let mut s = Summary::default();
    for pair in items.chunks(2) {
        let [Value::Atom(key), value] = pair else { continue };
        let key = key.to_ascii_uppercase();
        match (key.as_str(), value) {
            ("UID", v) => s.uid = v.number()?,
            ("RFC822.SIZE", v) => s.size = v.number().unwrap_or(0),
            ("FLAGS", Value::List(flags)) => {
                for f in flags.iter().filter_map(Value::atom) {
                    s.seen |= f.eq_ignore_ascii_case("\\Seen");
                    s.answered |= f.eq_ignore_ascii_case("\\Answered");
                }
            }
            (k, Value::Text(t)) if k.starts_with("BODY[HEADER") => s.header = t.clone(),
            _ => {}
        }
    }
    (s.uid != 0).then_some(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_responses() {
        let r = parse(b"3 FETCH (UID 9 FLAGS (\\Seen) BODY[HEADER.FIELDS (FROM TO)] {11}\r\nSubject: a) RFC822.SIZE 12)\r\n");
        let s = summary(&r).unwrap();
        assert_eq!((s.uid, s.seen, s.size), (9, true, 12));
        assert_eq!(s.header, b"Subject: a)");
        assert_eq!(literal(b"* 1 FETCH (BODY[] {42}\r\n"), Some(42));
        assert_eq!(parse(b"LIST (\\HasNoChildren) \"/\" \"a \\\"b\\\"\"")[3], Value::Text(b"a \"b\"".to_vec()));
        // Nonsense must not hang or panic.
        parse(&b"(".repeat(1000));
        parse(b"{99999999999999999999}\r\n\"abc");
        parse(b"{18446744073709551615}\r\nx");
    }

    #[test]
    fn folder_names() {
        assert_eq!(decode_name("Entw&APw-rfe &- x"), "Entwürfe & x");
        assert_eq!(decode_name("A&B"), "A&B");
        assert_eq!(role("[Gmail]/Sent Mail", &[Value::Atom("\\Sent".into())]), Role::Sent);
    }
}
