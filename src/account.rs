//! The mail accounts, in ~/.config/rmail/account (readable by its owner only). With one account
//! the file is what rmail 0.2 wrote; each further one follows a line `[account]`.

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
    /// Do not write the password to the file.
    pub forget: bool,
}

const NEXT: &str = "[account]";

/// All accounts and the one that was used last.
#[derive(Default, Debug)]
pub struct Accounts {
    pub list: Vec<Account>,
    pub current: usize,
}

impl Accounts {
    pub fn parse(text: &str) -> Self {
        let mut all = Accounts::default();
        let mut block = String::new();
        for line in text.lines().chain([NEXT]) {
            if line == NEXT {
                let a = Account::parse(&block);
                if !a.email.is_empty() {
                    all.list.push(a);
                }
                block.clear();
            } else if let Some(n) = line.strip_prefix("current=") {
                all.current = n.parse().unwrap_or(0);
            } else {
                block.push_str(line);
                block.push('\n');
            }
        }
        if all.current >= all.list.len() {
            all.current = 0;
        }
        all
    }

    pub fn text(&self) -> String {
        let blocks: Vec<String> = self.list.iter().map(Account::text).collect();
        let current = if self.current > 0 { format!("current={}\n", self.current) } else { String::new() };
        current + &blocks.join(&format!("{NEXT}\n"))
    }

    /// The account in use; an empty one when there is none yet.
    pub fn now(&self) -> Account {
        self.list.get(self.current).cloned().unwrap_or_default()
    }

    /// Stores `a` over account `at`, or as a new one, and makes it the current one. An account
    /// that is already there with the same address and server is replaced, not doubled.
    pub fn put(&mut self, at: Option<usize>, a: Account) {
        let same = |b: &Account| b.email.eq_ignore_ascii_case(&a.email) && b.imap_host.eq_ignore_ascii_case(&a.imap_host);
        match at.filter(|&i| i < self.list.len()).or_else(|| self.list.iter().position(same)) {
            Some(i) => {
                self.list[i] = a;
                self.current = i;
            }
            None => {
                self.list.push(a);
                self.current = self.list.len() - 1;
            }
        }
    }

    pub fn remove_current(&mut self) {
        if self.current < self.list.len() {
            self.list.remove(self.current);
        }
        self.current = 0;
    }

    pub fn load() -> Self {
        Self::parse(&std::fs::read_to_string(path()).unwrap_or_default())
    }

    pub fn save(&self) -> std::io::Result<()> {
        let path = path();
        if let Some(dir) = path.parent() {
            std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
        }
        // Written aside first, so that a full card does not lose the accounts.
        let new = path.with_extension("new");
        let mut file = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&new)?;
        file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
        file.write_all(self.text().as_bytes())?;
        file.sync_all()?;
        std::fs::rename(new, path)
    }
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
        a.forget = a.password.is_empty();
        a
    }

    pub fn text(&self) -> String {
        format!(
            "name={}\nemail={}\nuser={}\npassword={}\nimap_host={}\nimap_port={}\nsmtp_host={}\nsmtp_port={}\n",
            self.name,
            self.email,
            self.user,
            if self.forget { "" } else { &self.password },
            self.imap_host,
            self.imap_port,
            self.smtp_host,
            self.smtp_port
        )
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
        assert_eq!(Account::parse(&a.text()), a);
        let forgotten = Account { forget: true, ..a.clone() };
        assert_eq!(Account::parse(&forgotten.text()).password, "");
        assert_eq!(security(&a.smtp_host, 587), Security::StartTls);
        assert_eq!(security(&a.imap_host, 143), Security::StartTls);
    }

    #[test]
    fn several_accounts() {
        // A file written by rmail 0.2 is one account.
        let old = "name=A\nemail=a@x.id\nuser=\npassword=[account]\nimap_host=mail.x.id\nimap_port=993\nsmtp_host=mail.x.id\nsmtp_port=465\n";
        let mut all = Accounts::parse(old);
        assert_eq!((all.list.len(), all.current, all.text().as_str()), (1, 0, old));
        assert_eq!(all.list[0].password, "[account]");

        let b = Account { email: "b@y.id".into(), imap_host: "imap.y.id".into(), password: "rahasia".into(), forget: true, ..all.now() };
        all.put(None, b.clone());
        let read = Accounts::parse(&all.text());
        assert_eq!((read.list.len(), read.current), (2, 1));
        assert_eq!(read.list[0], all.list[0]);
        assert_eq!(read.now().password, "");
        assert!(!all.text().contains("rahasia"));

        // The same address and server again replaces, it does not double.
        all.put(None, b);
        assert_eq!(all.list.len(), 2);
        all.remove_current();
        assert_eq!((all.list.len(), all.now().email.as_str()), (1, "a@x.id"));
        assert_eq!(Accounts::parse("").now(), Account::default());
    }
}
