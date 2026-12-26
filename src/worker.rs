//! The thread that talks to the servers, so that the window never waits for the network.

use crate::account::{security, Account};
use crate::imap::{Folder, Imap, Role, Summary};
use crate::mail::{self, Letter};
use crate::{remote, web};
use ruztpi_html::View;
use crate::smtp;
use std::io::{self, Write};
use std::os::unix::net::UnixStream;
use std::sync::mpsc::{Receiver, Sender};

/// Messages listed at a time.
pub const PAGE: u32 = 100;
/// Messages bigger than this are not opened: they would not fit in the memory of a Pi 1.
const MAX_MESSAGE: u32 = 25 << 20;

pub struct Draft {
    pub raw: Vec<u8>,
    pub from: String,
    pub to: Vec<String>,
    /// Where to keep a copy.
    pub sent: Option<String>,
    /// The message this one answers.
    pub answers: Option<(String, u32)>,
}

pub enum Job {
    Connect(Account),
    /// The newest messages of a folder.
    Open(String),
    /// Messages older than the `shown` newest ones.
    Older { folder: String, shown: u32 },
    Fetch { folder: String, uid: u32, size: u32, width: i32 },
    Unread { folder: String, uid: u32 },
    Delete { folder: String, uid: u32, trash: Option<String> },
    Send(Box<Draft>),
}

pub struct Row {
    pub uid: u32,
    pub seen: bool,
    pub answered: bool,
    pub size: u32,
    pub from: String,
    pub to: String,
    pub subject: String,
    pub date: String,
}

pub enum Event {
    Connected(Vec<Folder>),
    Listed { folder: String, total: u32, rows: Vec<Row> },
    Older { folder: String, total: u32, rows: Vec<Row> },
    Opened { folder: String, uid: u32, letter: Box<Letter>, page: Option<Box<View>> },
    /// Picture number `index` of the open message, asked for as batch `batch`.
    Picture { batch: u32, index: usize, data: Option<Vec<u8>> },
    Unread { folder: String, uid: u32 },
    Deleted { folder: String, uid: u32 },
    /// The message left; the text says what else did not work.
    Sent(Option<String>),
    /// Signing in failed or a job did.
    Failed { connecting: bool, sending: bool, error: String },
}

fn rows(list: Vec<Summary>) -> Vec<Row> {
    list.into_iter()
        .map(|s| {
            let (from, to, subject, date) = mail::headline(&s.header);
            Row { uid: s.uid, seen: s.seen, answered: s.answered, size: s.size, from, to, subject, date }
        })
        .collect()
}

#[derive(Default)]
struct Session {
    account: Account,
    imap: Option<Imap>,
}

impl Session {
    fn imap(&mut self) -> io::Result<&mut Imap> {
        if self.imap.is_none() {
            let a = &self.account;
            let mut imap = Imap::connect(&a.imap_host, a.imap_port, security(&a.imap_host, a.imap_port))?;
            imap.login(a.login(), &a.password)?;
            self.imap = Some(imap);
        }
        Ok(self.imap.as_mut().expect("just connected"))
    }

    fn run(&mut self, job: &Job) -> io::Result<Event> {
        Ok(match job {
            Job::Connect(account) => {
                if let Some(mut old) = self.imap.take() {
                    old.logout();
                }
                self.account = account.clone();
                Event::Connected(self.imap()?.folders()?)
            }
            Job::Open(folder) => {
                let imap = self.imap()?;
                let total = imap.select(folder)?;
                let first = total.saturating_sub(PAGE - 1).max(1);
                Event::Listed { folder: folder.clone(), total, rows: rows(imap.list(first, total)?) }
            }
            Job::Older { folder, shown } => {
                let imap = self.imap()?;
                let total = imap.select(folder)?;
                let last = total.saturating_sub(*shown);
                let first = last.saturating_sub(PAGE - 1).max(1);
                Event::Older { folder: folder.clone(), total, rows: rows(imap.list(first, last)?) }
            }
            Job::Fetch { folder, uid, size, width } => {
                if *size > MAX_MESSAGE {
                    return Err(io::Error::other(format!("pesan {} MB, terlalu besar / too large", size >> 20)));
                }
                let imap = self.imap()?;
                imap.select(folder)?;
                let raw = imap.fetch(*uid)?;
                // A read-only folder is no reason to hide the message.
                let _ = imap.flag(*uid, "\\Seen", true);
                let letter = Box::new(mail::read(&raw));
                let page = web::prepare(&letter, *width);
                Event::Opened { folder: folder.clone(), uid: *uid, letter, page }
            }
            Job::Unread { folder, uid } => {
                let imap = self.imap()?;
                imap.select(folder)?;
                imap.flag(*uid, "\\Seen", false)?;
                Event::Unread { folder: folder.clone(), uid: *uid }
            }
            Job::Delete { folder, uid, trash } => {
                let imap = self.imap()?;
                imap.select(folder)?;
                imap.delete(*uid, trash.as_deref())?;
                Event::Deleted { folder: folder.clone(), uid: *uid }
            }
            Job::Send(draft) => {
                let a = &self.account;
                let server = smtp::Server {
                    host: &a.smtp_host,
                    port: a.smtp_port,
                    security: security(&a.smtp_host, a.smtp_port),
                    user: a.login(),
                    password: &a.password,
                };
                smtp::send(&server, &draft.from, &draft.to, &draft.raw)?;
                // From here on nothing may report failure: sending again would double the mail.
                let gmail = a.smtp_host.ends_with(".gmail.com");
                let mut note = None;
                // Gmail keeps the copy by itself.
                if let Some(sent) = draft.sent.as_deref().filter(|_| !gmail) {
                    let kept = self.imap().and_then(|i| i.append(sent, &draft.raw));
                    if let Err(e) = kept {
                        self.imap = None;
                        note = Some(e.to_string());
                    }
                }
                if let Some((folder, uid)) = &draft.answers {
                    let marked = self.imap().and_then(|i| {
                        i.select(folder)?;
                        i.flag(*uid, "\\Answered", true)
                    });
                    if marked.is_err() {
                        self.imap = None;
                    }
                }
                Event::Sent(note)
            }
        })
    }
}

pub fn run(jobs: Receiver<Job>, events: Sender<Event>, mut wake: UnixStream) {
    let mut session = Session::default();
    for job in jobs {
        // Servers drop idle connections: reading jobs get a second try on a new one.
        let fresh = session.imap.is_none();
        let again = matches!(job, Job::Open(_) | Job::Older { .. } | Job::Fetch { .. } | Job::Unread { .. });
        let mut result = session.run(&job);
        let lost = |e: &io::Error| e.kind() != io::ErrorKind::PermissionDenied;
        if result.as_ref().is_err_and(lost) && !matches!(job, Job::Send(_)) {
            session.imap = None;
            if again && !fresh {
                result = session.run(&job);
            }
        }
        let event = result.unwrap_or_else(|e| Event::Failed {
            connecting: matches!(job, Job::Connect(_)),
            sending: matches!(job, Job::Send(_)),
            error: mail::clean(&e.to_string()),
        });
        if events.send(event).is_err() {
            break;
        }
        let _ = wake.write(&[0]);
    }
    if let Some(mut imap) = session.imap.take() {
        imap.logout();
    }
}

/// Fetches the pictures of a message, one after the other, apart from the mail connection.
pub fn pictures(batch: u32, list: Vec<(usize, String)>, events: Sender<Event>, mut wake: UnixStream) {
    std::thread::spawn(move || {
        let mut total = 0;
        for (index, address) in list {
            let data = (total < web::MAX_DOWNLOAD).then(|| remote::picture(&address).ok()).flatten();
            total += data.as_ref().map_or(0, Vec::len);
            if events.send(Event::Picture { batch, index, data }).is_err() || wake.write(&[0]).is_err() {
                break;
            }
        }
    });
}

/// The folder a role stands for, if the server has one.
pub fn folder_of(folders: &[Folder], role: Role) -> Option<String> {
    folders.iter().find(|f| f.role == role).map(|f| f.raw.clone())
}
