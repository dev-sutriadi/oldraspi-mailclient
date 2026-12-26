//! Reading received messages and writing new ones.

use mail_builder::headers::address::Address as To;
use mail_builder::MessageBuilder;
use mail_parser::{DateTime, Message, MessageParser, PartKind};

/// Seconds east of Greenwich of the local time zone now.
fn zone() -> i64 {
    // SAFETY: localtime_r fills the structure that is passed to it.
    unsafe {
        let now = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&now, &mut tm);
        tm.tm_gmtoff as i64
    }
}

/// "25/12/2026 17:50" in local time.
pub fn local_date(date: Option<DateTime>) -> String {
    let Some(date) = date.filter(DateTime::is_valid) else { return String::new() };
    let d = DateTime::from_timestamp(date.to_timestamp() + zone());
    format!("{:02}/{:02}/{} {:02}:{:02}", d.day, d.month, d.year, d.hour, d.minute)
}

/// Removes control characters, which have no place on one line of a list.
pub fn clean(s: &str) -> String {
    s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect()
}

/// Names and addresses, for showing and for the address fields.
pub fn people(list: Option<mail_parser::AddressList>) -> Vec<(String, String)> {
    list.into_iter()
        .flat_map(|l| l.mailboxes().collect::<Vec<_>>())
        .map(|m| (clean(m.name().unwrap_or_default()), clean(m.address().unwrap_or_default())))
        .collect()
}

pub fn shown(p: &(String, String)) -> String {
    match (p.0.is_empty(), p.1.is_empty()) {
        (true, _) => p.1.clone(),
        (false, true) => p.0.clone(),
        _ => format!("{} <{}>", p.0, p.1),
    }
}

/// The form used in an address field, with quotes where a comma would split the name.
pub fn field(p: &(String, String)) -> String {
    if p.0.contains([',', ';', '<', '>', '"']) {
        format!("\"{}\" <{}>", p.0.replace(['"', '\\'], ""), p.1)
    } else {
        shown(p)
    }
}

/// Splits an address field into names and addresses.
pub fn addresses(text: &str) -> Result<Vec<(String, String)>, String> {
    let mut parts = vec![String::new()];
    let mut quoted = false;
    for c in text.chars() {
        match c {
            '"' => quoted = !quoted,
            ',' | ';' if !quoted => {
                parts.push(String::new());
                continue;
            }
            _ => {}
        }
        parts.last_mut().unwrap().push(c);
    }
    let mut out = Vec::new();
    for part in parts.iter().map(|p| p.trim()).filter(|p| !p.is_empty()) {
        let (name, address) = match (part.rfind('<'), part.strip_suffix('>')) {
            (Some(at), Some(head)) => (part[..at].trim().trim_matches('"'), head[at + 1..].trim()),
            _ => ("", part),
        };
        let ok = !name.contains(['<', '>']) && address.split_once('@').is_some_and(|(a, b)| !a.is_empty() && !b.is_empty() && !b.contains('@'))
            && !address.chars().any(|c| c.is_whitespace() || c.is_control() || "<>\"(),;:\\".contains(c));
        if !ok {
            return Err(part.to_string());
        }
        out.push((clean(name), address.to_string()));
    }
    Ok(out)
}

pub struct Attachment {
    pub name: String,
    pub kind: String,
    pub data: Vec<u8>,
}

/// A message opened for reading.
/// Largest HTML body that is laid out; a longer message is read as plain text.
pub const MAX_HTML: usize = 512 * 1024;

#[derive(Default)]
pub struct Letter {
    pub from: Vec<(String, String)>,
    pub reply_to: Vec<(String, String)>,
    pub to: Vec<(String, String)>,
    pub cc: Vec<(String, String)>,
    pub subject: String,
    pub date: String,
    pub text: String,
    /// The HTML body, if the message has one that is not too long.
    pub html: Option<String>,
    /// Pictures carried inside the message, by the name the HTML uses for them (`cid:`).
    pub inline: Vec<(String, Vec<u8>)>,
    pub id: String,
    pub references: Vec<String>,
    pub attachments: Vec<Attachment>,
}

/// A file name that is safe to suggest for saving.
fn file_name(name: &str) -> String {
    let name = clean(name.rsplit(['/', '\\']).next().unwrap_or(""));
    let name = name.trim().trim_start_matches('.');
    if name.is_empty() { "lampiran".into() } else { name.to_string() }
}

fn html_of(message: &Message) -> Option<String> {
    let mut html = String::new();
    for part in message.parts().filter(|p| p.in_html_body() && matches!(p.kind(), PartKind::Html)) {
        html.push_str(&part.text().unwrap_or_default());
        if html.len() > MAX_HTML {
            return None;
        }
    }
    (!html.trim().is_empty()).then_some(html)
}

fn inline_of(message: &Message) -> Vec<(String, Vec<u8>)> {
    message
        .parts()
        .filter(|p| p.content_type().is_some_and(|c| c.ctype().eq_ignore_ascii_case("image")))
        .filter_map(|p| Some((p.content_id()?.trim_matches(['<', '>']).to_string(), p.decoded().into_owned())))
        .collect()
}

pub fn read(raw: &[u8]) -> Letter {
    let Some(message) = MessageParser::new().parse(raw) else { return Letter::default() };
    let mut text = String::new();
    for part in message.text_bodies() {
        text.push_str(&part);
    }
    let attachments = message
        .attachments()
        .map(|p| {
            let kind = p.content_type().map(|c| format!("{}/{}", c.ctype(), c.subtype().unwrap_or("octet-stream")));
            let name = p.attachment_name().map(file_name).unwrap_or_else(|| {
                if p.is_message() { "pesan.eml".into() } else { "lampiran".into() }
            });
            let data = if p.is_message() { p.raw_body().to_vec() } else { p.decoded().into_owned() };
            Attachment { name, kind: kind.unwrap_or_else(|| "application/octet-stream".into()), data }
        })
        .collect();
    Letter {
        from: people(message.from()),
        reply_to: people(message.reply_to()),
        to: people(message.to()),
        cc: people(message.cc()),
        subject: clean(message.subject().unwrap_or_default()),
        date: local_date(message.date()),
        text: text.replace('\r', "").replace('\t', "    "),
        html: html_of(&message),
        inline: inline_of(&message),
        id: message.message_id().unwrap_or_default().to_string(),
        references: message.references().map(|r| r.iter().map(str::to_string).collect()).unwrap_or_default(),
        attachments,
    }
}

/// From, To, Subject and date of one line of the message list.
pub fn headline(header: &[u8]) -> (String, String, String, String) {
    let Some(m) = MessageParser::new().parse(header) else { return Default::default() };
    let short = |list: Option<mail_parser::AddressList>| {
        people(list).iter().map(|p| if p.0.is_empty() { p.1.clone() } else { p.0.clone() }).collect::<Vec<_>>().join(", ")
    };
    (short(m.from()), short(m.to()), clean(m.subject().unwrap_or_default()), local_date(m.date()))
}

/// The text of a message quoted below a reply.
pub fn quote(letter: &Letter, english: bool) -> String {
    let who = letter.from.first().map(shown).unwrap_or_default();
    let mut out = if english {
        format!("\n\nOn {}, {who} wrote:\n", letter.date)
    } else {
        format!("\n\nPada {}, {who} menulis:\n", letter.date)
    };
    for line in letter.text.trim_end().lines() {
        out.push_str(if line.starts_with('>') { ">" } else { "> " });
        out.push_str(line);
        out.push('\n');
    }
    out
}

/// What is needed to build a message to send.
pub struct Outgoing<'a> {
    pub from: (&'a str, &'a str),
    pub to: &'a [(String, String)],
    pub cc: &'a [(String, String)],
    pub subject: &'a str,
    pub text: &'a str,
    pub in_reply_to: &'a str,
    pub references: &'a [String],
    pub attachments: &'a [Attachment],
}

fn list(people: &[(String, String)]) -> Vec<To<'_>> {
    people.iter().map(|p| To::new_address((!p.0.is_empty()).then_some(p.0.as_str()), p.1.as_str())).collect()
}

/// The finished message. Bcc recipients are only given to the server, never written into it.
pub fn build(m: &Outgoing) -> std::io::Result<Vec<u8>> {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    let domain = m.from.1.rsplit('@').next().unwrap_or("localhost");
    let id = format!("{}.{}.rmail@{domain}", now.as_nanos(), std::process::id());
    let mut b = MessageBuilder::new()
        .from(To::new_address((!m.from.0.is_empty()).then_some(m.from.0), m.from.1))
        .subject(m.subject)
        .date(now.as_secs() as i64)
        .message_id(id)
        .header("User-Agent", mail_builder::headers::text::Text::new(concat!("rmail ", env!("CARGO_PKG_VERSION"))))
        .text_body(m.text);
    if !m.to.is_empty() {
        b = b.to(list(m.to));
    }
    if !m.cc.is_empty() {
        b = b.cc(list(m.cc));
    }
    if !m.in_reply_to.is_empty() {
        b = b.in_reply_to(m.in_reply_to);
        let mut all: Vec<&str> = m.references.iter().map(String::as_str).collect();
        all.push(m.in_reply_to);
        b = b.references(all);
    }
    for a in m.attachments {
        b = b.attachment(a.kind.as_str(), a.name.as_str(), a.data.as_slice());
    }
    b.write_to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn address_fields() {
        let got = addresses("a@x.id, \"Budi, S.T.\" <b@x.id>; Cici <c@x.id>,").unwrap();
        assert_eq!(got.len(), 3);
        assert_eq!(got[1], ("Budi, S.T.".into(), "b@x.id".into()));
        assert_eq!(addresses(&field(&got[1])).unwrap()[0], got[1]);
        for bad in ["budi", "a@b@c", "a b@x.id", "<a@x.id>\r\nRCPT TO:<z@x.id>"] {
            assert!(addresses(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn what_is_built_can_be_read() {
        let to = [("Ani Wijaya".to_string(), "ani@example.com".to_string())];
        let files = [Attachment { name: "cobá.bin".into(), kind: "application/octet-stream".into(), data: vec![0, 255, 7] }];
        let raw = build(&Outgoing {
            from: ("Indra", "indra@example.com"),
            to: &to,
            cc: &[],
            subject: "Halo dunia é",
            text: "Baris satu\n.titik\n",
            in_reply_to: "abc@x",
            references: &[],
            attachments: &files,
        })
        .unwrap();
        let l = read(&raw);
        assert_eq!(l.subject, "Halo dunia é");
        assert_eq!(l.to, to);
        assert_eq!(l.text, "Baris satu\n.titik\n");
        assert_eq!(l.attachments[0].name, "cobá.bin");
        assert_eq!(l.attachments[0].data, [0, 255, 7]);
        assert_eq!(file_name("../../.bashrc"), "bashrc");
    }

    #[test]
    fn html_and_its_pictures() {
        let raw = b"MIME-Version: 1.0\r\nContent-Type: multipart/related; boundary=b\r\n\r\n\
--b\r\nContent-Type: text/html\r\n\r\n<p>Halo <img src=\"cid:logo@x\"></p>\r\n\
--b\r\nContent-Type: image/png\r\nContent-ID: <logo@x>\r\nContent-Transfer-Encoding: base64\r\n\r\niVBORw==\r\n--b--\r\n";
        let l = read(raw);
        assert!(l.html.unwrap().contains("cid:logo@x"));
        assert_eq!(l.inline, [("logo@x".to_string(), vec![0x89, b'P', b'N', b'G'])]);
        assert_eq!(l.text.trim(), "Halo");
        assert_eq!(read(b"Subject: a\r\n\r\nteks <b>biasa</b>").html, None);
    }
}
