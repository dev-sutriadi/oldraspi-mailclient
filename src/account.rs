//! The one mail account, in ~/.config/rmail/account (readable by its owner only).

use crate::net::Security;
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::PathBuf;

#[derive(Clone, Default, PartialEq, Debug)]
pub struct Account {
    pub name: String,
    pub email: String,
    /// Login name; the address when empty.
    pub user: String,
    /// Empty when not remembered.
    pub password: String,
    pub imap_host: String,
    pub imap_port: u16,
    pub smtp_host: String,
    pub smtp_port: u16,
}

/// The usual ports say how a connection is encrypted.
pub fn security(host: &str, port: u16) -> Security {
    match port {
        993 | 465 => Security::Tls,
        // Test servers on this computer.
        _ if crate::net::local(host) => Security::Plain,
        _ => Security::StartTls,
    }
}

/// Server names for an address, as a starting point.
pub fn guess(email: &str) -> (String, String) {
    let domain = email.rsplit('@').next().unwrap_or("").to_ascii_lowercase();
    match domain.as_str() {
        "" => (String::new(), String::new()),
        "gmail.com" | "googlemail.com" => ("imap.gmail.com".into(), "smtp.gmail.com".into()),
        "yahoo.com" | "yahoo.co.id" | "ymail.com" => ("imap.mail.yahoo.com".into(), "smtp.mail.yahoo.com".into()),
        _ => (format!("mail.{domain}"), format!("mail.{domain}")),
    }
}

pub fn path() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config"));
    base.join("rmail/account")
}

impl Account {
    pub fn login(&self) -> &str {
        if self.user.is_empty() { &self.email } else { &self.user }
    }

    pub fn complete(&self) -> bool {
        !self.email.is_empty()
            && !self.password.is_empty()
            && !self.imap_host.is_empty()
            && !self.smtp_host.is_empty()
    }

    pub fn parse(text: &str) -> Self {
        let mut a = Account { imap_port: 993, smtp_port: 465, ..Default::default() };
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else { continue };
            let text = value.to_string();
            match key {
                "name" => a.name = text,
                "email" => a.email = text,
                "user" => a.user = text,
                "password" => a.password = text,
                "imap_host" => a.imap_host = text,
                "imap_port" => a.imap_port = value.parse().unwrap_or(993),
                "smtp_host" => a.smtp_host = text,
                "smtp_port" => a.smtp_port = value.parse().unwrap_or(465),
                _ => {}
            }
        }
        a
    }

    pub fn text(&self, remember: bool) -> String {
        format!(
            "name={}\nemail={}\nuser={}\npassword={}\nimap_host={}\nimap_port={}\nsmtp_host={}\nsmtp_port={}\n",
            self.name,
            self.email,
            self.user,
            if remember { &self.password } else { "" },
            self.imap_host,
            self.imap_port,
            self.smtp_host,
            self.smtp_port
        )
    }

    pub fn load() -> Self {
        Self::parse(&std::fs::read_to_string(path()).unwrap_or_default())
    }

    pub fn save(&self, remember: bool) -> std::io::Result<()> {
        let path = path();
        if let Some(dir) = path.parent() {
            std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
        }
        let mut file = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&path)?;
        file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
        file.write_all(self.text(remember).as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_settings_and_forgets_password() {
        let a = Account {
            email: "a@example.com".into(),
            password: "p=ss word".into(),
            imap_host: "mail.example.com".into(),
            imap_port: 993,
            smtp_host: "mail.example.com".into(),
            smtp_port: 587,
            ..Default::default()
        };
        assert_eq!(Account::parse(&a.text(true)), a);
        assert_eq!(Account::parse(&a.text(false)).password, "");
        assert_eq!(security(&a.smtp_host, 587), Security::StartTls);
        assert_eq!(security(&a.imap_host, 143), Security::StartTls);
    }
}
