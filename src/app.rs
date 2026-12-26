//! The window: the list of folders and messages, the message that is open, the form for a new
//! message and the account settings.

use crate::account::{self, Account, Accounts};
use crate::editor::{Editor, ROW as TEXT_ROW};
use crate::icons;
use crate::imap::{Folder, Role};
use crate::mail::{self, Attachment, Letter};
use crate::remote;
use crate::web::{self, Web};
use crate::worker::{self, folder_of, Draft, Event as Reply, Job, Row};
use crate::x::{Res, X};
use ruztpi_dialog::{Answer, FileDialog, MessageBox, Outcome};
use ruztpi_field::{Edit, TextField};
use ruztpi_html::{Fb, Fonts as PageFonts};
use ruztpi_ui::draw::{button, Canvas, Fonts, Rect, DARK, FACE, HILITE, LIGHT, SHADOW};
use ruztpi_ui::{tr, Chrome, Hit, Item, Layout, Menu, Part, ScrollBar, State, BAR};
use std::io::Read;
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{ConnectionExt as _, KeyButMask, KeyPressEvent, ModMask, Window};
use x11rb::protocol::Event;

const TITLE: &str = "Ruztpi Mail";
const FOLDERS_W: i32 = 150;
const ROW: i32 = 17;
const HEAD: i32 = 18;
/// The line that offers to load the pictures.
const PICTURES_H: i32 = 24;
/// Pixels that one step of the wheel or of an arrow moves a page.
const PAGE_STEP: i32 = 48;
const REFRESH: Duration = Duration::from_secs(300);
/// Files attached to one message, together.
const MAX_ATTACHED: usize = 15 << 20;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Command {
    Account,
    AddAccount,
    RemoveAccount,
    SaveAttachment,
    Quit,
    Get,
    New,
    Reply,
    ReplyAll,
    Forward,
    Delete,
    Unread,
    Older,
    Plain,
    Pictures,
    Send,
    Attach,
    Discard,
    About,
}

use Command as C;

const FILE: &[Item<C>] = &[
    Some((C::AddAccount, "&Tambah akun...", "&Add account...", "")),
    Some((C::Account, "&Ubah akun...", "Ac&count settings...", "")),
    Some((C::RemoveAccount, "&Hapus akun...", "&Remove account...", "")),
    None,
    Some((C::SaveAttachment, "&Simpan lampiran...", "&Save attachment...", "Ctrl+S")),
    None,
    Some((C::Quit, "&Keluar", "E&xit", "Ctrl+Q")),
];
const MESSAGE: &[Item<C>] = &[
    Some((C::New, "&Tulis baru", "&New message", "Ctrl+N")),
    Some((C::Reply, "&Balas", "&Reply", "Ctrl+R")),
    Some((C::ReplyAll, "Balas &semua", "Reply &all", "Ctrl+Shift+R")),
    Some((C::Forward, "Te&ruskan", "&Forward", "Ctrl+L")),
    None,
    Some((C::Unread, "Tandai belum &dibaca", "Mark as &unread", "Ctrl+U")),
    Some((C::Delete, "&Hapus", "&Delete", "Del")),
    None,
    Some((C::Send, "&Kirim", "&Send", "Ctrl+Enter")),
    Some((C::Attach, "&Lampirkan berkas...", "Attac&h file...", "")),
    Some((C::Discard, "Bata&lkan tulisan", "D&iscard draft", "Esc")),
];
const VIEW: &[Item<C>] = &[
    Some((C::Get, "&Ambil surat", "&Get mail", "F5")),
    Some((C::Older, "Pesan &lebih lama", "&Older messages", "")),
    None,
    Some((C::Plain, "Teks &biasa", "Plain &text", "Ctrl+T")),
    Some((C::Pictures, "Tampilkan &gambar", "Show &pictures", "Ctrl+G")),
];
const HELP: &[Item<C>] = &[Some((C::About, "&Tentang", "&About", ""))];
const MENUS: &[Menu<C>] = &[
    ("&Berkas", "&File", FILE),
    ("&Pesan", "&Message", MESSAGE),
    ("&Tampilan", "&View", VIEW),
    ("Ban&tuan", "&Help", HELP),
];
const TOOLS: &[Option<C>] = &[
    Some(C::Get),
    None,
    Some(C::New),
    Some(C::Reply),
    Some(C::ReplyAll),
    Some(C::Forward),
    None,
    Some(C::Delete),
    None,
    Some(C::Send),
    Some(C::Attach),
];

fn icon(c: C) -> &'static [&'static str] {
    match c {
        C::Get => &icons::GET,
        C::New => &icons::NEW,
        C::Reply => &icons::REPLY,
        C::ReplyAll => &icons::REPLY_ALL,
        C::Forward => &icons::FORWARD,
        C::Delete => &icons::DELETE,
        C::Send => &icons::SEND,
        _ => &icons::ATTACH,
    }
}

fn hint(c: C) -> &'static str {
    match c {
        C::Account => tr("Ubah akun email ini", "Change this mail account"),
        C::AddAccount => tr("Tambah akun email", "Add a mail account"),
        C::RemoveAccount => tr("Hapus akun ini dari Ruztpi Mail", "Remove this account from Ruztpi Mail"),
        C::SaveAttachment => tr("Simpan lampiran pesan ini", "Save an attachment of this message"),
        C::Quit => tr("Tutup aplikasi", "Close the program"),
        C::Get => tr("Ambil surat baru", "Get new mail"),
        C::New => tr("Tulis pesan baru", "Write a new message"),
        C::Reply => tr("Balas pengirim", "Reply to the sender"),
        C::ReplyAll => tr("Balas semua penerima", "Reply to everyone"),
        C::Forward => tr("Teruskan pesan ini", "Forward this message"),
        C::Delete => tr("Hapus pesan", "Delete the message"),
        C::Unread => tr("Tandai belum dibaca", "Mark as unread"),
        C::Older => tr("Tampilkan pesan yang lebih lama", "List older messages"),
        C::Plain => tr("Baca tanpa tampilan HTML", "Read without the HTML layout"),
        C::Pictures => tr("Muat gambar dari internet", "Load the pictures from the internet"),
        C::Send => tr("Kirim pesan", "Send the message"),
        C::Attach => tr("Lampirkan berkas", "Attach a file"),
        C::Discard => tr("Buang tulisan ini", "Discard this draft"),
        C::About => tr("Tentang aplikasi ini", "About this program"),
    }
}

static LAYOUT: Layout<C> = Layout { menus: MENUS, tools: TOOLS, icon, color: ruztpi_icons::color, hint, fields: &[130] };

#[derive(Clone, Copy, PartialEq)]
enum Screen {
    Setup,
    Main,
    Compose,
}

#[derive(Clone, Copy)]
enum Side {
    Account(usize),
    Folder(usize),
}

/// What a message box was asked for.
enum Then {
    Nothing,
    Delete,
    Discard,
    Quit,
    Browse(String),
    RemoveAccount,
}

enum Purpose {
    Save(usize),
    Attach,
}

enum Modal {
    Message(Box<MessageBox>, Then),
    File(Box<FileDialog>, Purpose),
}

const LABELS: [(&str, &str); 8] = [
    ("Nama Anda", "Your name"),
    ("Alamat email", "Email address"),
    ("Kata sandi", "Password"),
    ("Server IMAP", "IMAP server"),
    ("Port IMAP", "IMAP port"),
    ("Server SMTP", "SMTP server"),
    ("Port SMTP", "SMTP port"),
    ("Nama pengguna", "User name"),
];
const PASSWORD: usize = 2;

struct Setup {
    /// A further account is being entered, not the current one changed.
    adding: bool,
    fields: [TextField; 8],
    focus: usize,
    remember: bool,
}

impl Setup {
    fn new(a: &Account, remember: bool) -> Self {
        let port = |p: u16, d: u16| if p == 0 { d } else { p }.to_string();
        let values = [
            a.name.clone(),
            a.email.clone(),
            a.password.clone(),
            a.imap_host.clone(),
            port(a.imap_port, 993),
            a.smtp_host.clone(),
            port(a.smtp_port, 465),
            a.user.clone(),
        ];
        let fields = values.map(|v| {
            let mut f = TextField::default();
            f.set(v);
            f.move_to(f.text().len(), false);
            f
        });
        let focus = if a.email.is_empty() { 0 } else { PASSWORD };
        Setup { adding: false, fields, focus, remember }
    }

    fn account(&self) -> Account {
        let get = |i: usize| self.fields[i].text().trim().to_string();
        Account {
            name: get(0),
            email: get(1),
            password: self.fields[PASSWORD].text().to_string(),
            imap_host: get(3),
            imap_port: get(4).parse().unwrap_or(0),
            smtp_host: get(5),
            smtp_port: get(6).parse().unwrap_or(0),
            user: get(7),
            forget: !self.remember,
        }
    }

    /// Fills the server names from the address, without touching what was typed.
    fn suggest(&mut self) {
        let (imap, smtp) = account::guess(self.fields[1].text().trim());
        if self.fields[1].text().contains('@') {
            for (i, v) in [(3, imap), (5, smtp)] {
                if self.fields[i].text().is_empty() {
                    self.fields[i].set(v);
                }
            }
        }
    }
}

struct Compose {
    /// To, Cc, Bcc and Subject.
    fields: [TextField; 4],
    body: Editor,
    /// 0 to 3 are the fields, 4 is the body.
    focus: usize,
    attachments: Vec<Attachment>,
    in_reply_to: String,
    references: Vec<String>,
    answers: Option<(String, u32)>,
    sending: bool,
    /// What it looked like when it was opened, to know whether something would be lost.
    before: (String, usize),
}

impl Compose {
    fn fingerprint(&self) -> (String, usize) {
        let text: Vec<&str> = self.fields.iter().map(TextField::text).chain([self.body.text()]).collect();
        (text.join("\u{1}"), self.attachments.len())
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Drag {
    None,
    List(i32),
    Text(i32),
    Select,
    Field,
}

pub struct App {
    x: X,
    win: Window,
    canvas: Canvas,
    shown: Option<Canvas>,
    f: Fonts,
    chrome: Chrome<C>,
    keys: Vec<[u32; 2]>,
    first_key: u8,
    jobs: Sender<Job>,
    replies: Receiver<Reply>,
    wake: UnixStream,
    quit: bool,
    dirty: bool,

    screen: Screen,
    /// The account in use, one of `accounts`.
    account: Account,
    accounts: Accounts,
    /// Connections that were asked for and have not answered yet.
    connecting: u32,
    connected: bool,
    setup: Setup,
    compose: Option<Compose>,
    modal: Option<Modal>,
    pending: u32,
    note: String,

    folders: Vec<Folder>,
    folder: usize,
    folder_top: usize,
    total: u32,
    rows: Vec<Row>,
    selected: Option<usize>,
    list_top: usize,
    /// The open message and its uid.
    letter: Option<(u32, Box<Letter>)>,
    body: Editor,
    /// The HTML layout of the open message, if it has HTML.
    web: Option<Web>,
    page_fonts: Option<PageFonts>,
    /// Read HTML messages as plain text.
    plain: bool,
    /// The address of the link under the pointer.
    hover: Option<String>,
    /// For the threads that fetch pictures, and the number of the latest request.
    pictures: (Sender<Reply>, UnixStream),
    batch: u32,
    /// Fetch the selected message at this moment: the arrow keys do not wait for each one.
    fetch_at: Option<Instant>,
    refresh_at: Instant,
    /// The pending request was not asked for, so its failure only goes to the status bar.
    quiet: bool,
    drag: Drag,
    last_click: (Instant, i32, i32),
}

impl App {
    pub fn new() -> Res<Self> {
        let x = X::open()?;
        let (sw, sh) = x.screen_size()?;
        let (w, h) = (900.min(sw - 16), 620.min(sh - 60));
        let win = x.window(w, h, TITLE, &crate::ICON, (560, 380))?;
        let mut f = Fonts::load();
        let chrome = Chrome::new(&LAYOUT, &mut f);
        let (jobs, job_rx) = channel();
        let (reply_tx, replies) = channel();
        let (wake, wake_tx) = UnixStream::pair()?;
        wake.set_nonblocking(true)?;
        let pictures = (reply_tx.clone(), wake_tx.try_clone()?);
        std::thread::spawn(move || worker::run(job_rx, reply_tx, wake_tx));
        let accounts = Accounts::load();
        let account = accounts.now();
        let remember = account.email.is_empty() || !account.forget;
        let mut app = App {
            x,
            win,
            canvas: Canvas::new(w, h),
            shown: None,
            f,
            chrome,
            keys: Vec::new(),
            first_key: 0,
            jobs,
            replies,
            wake,
            quit: false,
            dirty: true,
            screen: Screen::Setup,
            setup: Setup::new(&account, remember),
            account,
            accounts,
            connecting: 0,
            connected: false,
            compose: None,
            modal: None,
            pending: 0,
            note: String::new(),
            folders: Vec::new(),
            folder: 0,
            folder_top: 0,
            total: 0,
            rows: Vec::new(),
            selected: None,
            list_top: 0,
            letter: None,
            body: Editor::new(String::new(), true),
            web: None,
            page_fonts: PageFonts::new().ok(),
            plain: false,
            hover: None,
            pictures,
            batch: 0,
            fetch_at: None,
            refresh_at: Instant::now() + REFRESH,
            quiet: false,
            drag: Drag::None,
            last_click: (Instant::now(), -10, -10),
        };
        app.load_keys()?;
        if app.account.complete() {
            app.screen = Screen::Main;
            app.connect();
        }
        Ok(app)
    }

    fn load_keys(&mut self) -> Res<()> {
        let s = self.x.conn.setup();
        let (min, max) = (s.min_keycode, s.max_keycode);
        let m = self.x.conn.get_keyboard_mapping(min, max - min + 1)?.reply()?;
        let per = m.keysyms_per_keycode.max(1) as usize;
        self.first_key = min;
        self.keys = m.keysyms.chunks(per).map(|c| [c[0], c.get(1).copied().unwrap_or(0)]).collect();
        Ok(())
    }

    /// The symbol of a key with Shift, Caps Lock and Num Lock applied.
    fn symbol(&self, e: &KeyPressEvent) -> Option<u32> {
        let [plain, shifted] = *self.keys.get(e.detail.checked_sub(self.first_key)? as usize)?;
        let has = |m: ModMask| u16::from(e.state) & u16::from(m) != 0;
        let shift = has(ModMask::SHIFT);
        let letter = (0x61..=0x7a).contains(&plain);
        let upper = match plain {
            0xff80..=0xffbf => has(ModMask::M2) != shift,
            _ => shift != (letter && has(ModMask::LOCK)),
        };
        Some(match (upper, shifted) {
            (true, 0) if letter => plain - 32,
            (true, s) if s != 0 => s,
            _ => plain,
        })
    }

    fn send(&mut self, job: Job) {
        self.quiet = false;
        if self.jobs.send(job).is_ok() {
            self.pending += 1;
            self.dirty = true;
        }
    }

    pub fn run(&mut self) -> Res<()> {
        let mut next = None;
        while !self.quit {
            let mut moved = None;
            while let Some(ev) = match next.take() {
                Some(ev) => Some(ev),
                None => self.x.conn.poll_for_event()?,
            } {
                if let Event::MotionNotify(e) = ev {
                    moved = Some(e);
                    continue;
                }
                if let Some(e) = moved.take() {
                    self.motion(e.event_x.into(), e.event_y.into(), e.state);
                }
                self.event(ev)?;
            }
            if let Some(e) = moved {
                self.motion(e.event_x.into(), e.event_y.into(), e.state);
            }
            let mut junk = [0; 64];
            let _ = self.wake.read(&mut junk);
            while let Ok(r) = self.replies.try_recv() {
                self.receive(r);
            }
            self.timers();
            if self.dirty {
                self.present()?;
            }
            self.x.conn.flush()?;
            next = self.x.conn.poll_for_event()?;
            if next.is_none() && !self.quit {
                self.wait()?;
            }
        }
        Ok(())
    }

    fn timers(&mut self) {
        let now = Instant::now();
        if self.fetch_at.is_some_and(|t| t <= now) {
            self.fetch_at = None;
            self.open_selected();
        }
        if self.refresh_at <= now {
            self.refresh_at = now + REFRESH;
            if self.screen == Screen::Main && self.connected && self.pending == 0 {
                self.get();
                self.quiet = true;
            }
        }
    }

    fn wait(&self) -> Res<()> {
        let p = |fd| libc::pollfd { fd, events: libc::POLLIN, revents: 0 };
        let mut p = [p(self.x.conn.stream().as_raw_fd()), p(self.wake.as_raw_fd())];
        let until = self.fetch_at.map_or(self.refresh_at, |t| t.min(self.refresh_at));
        let ms = until.saturating_duration_since(Instant::now()).as_millis().min(600_000) as i32 + 1;
        // SAFETY: two valid pollfds are passed.
        if unsafe { libc::poll(p.as_mut_ptr(), 2, ms) } < 0 {
            let e = std::io::Error::last_os_error();
            if e.kind() != std::io::ErrorKind::Interrupted {
                return Err(e.into());
            }
        }
        Ok(())
    }

    fn event(&mut self, ev: Event) -> Res<()> {
        match ev {
            Event::Expose(e) if e.count == 0 => {
                self.shown = None;
                self.dirty = true;
            }
            Event::ConfigureNotify(e) if e.window == self.win => {
                let (w, h) = (i32::from(e.width), i32::from(e.height));
                if (w, h) != (self.canvas.w, self.canvas.h) {
                    self.canvas = Canvas::new(w, h);
                    self.shown = None;
                    self.dirty = true;
                }
            }
            Event::MappingNotify(_) => self.load_keys()?,
            Event::ClientMessage(e) if e.data.as_data32()[0] == self.x.a.WM_DELETE_WINDOW => self.command(C::Quit),
            Event::LeaveNotify(_) => {
                self.chrome.leave();
                self.hover = None;
                self.dirty = true;
            }
            Event::ButtonPress(e) => {
                let (x, y) = (i32::from(e.event_x), i32::from(e.event_y));
                let shift = u16::from(e.state) & u16::from(ModMask::SHIFT) != 0;
                match e.detail {
                    1 => self.press(x, y, shift),
                    4 | 5 => self.wheel(x, y, e.detail == 5),
                    _ => {}
                }
                self.dirty = true;
            }
            Event::ButtonRelease(e) if e.detail == 1 => {
                self.release(e.event_x.into(), e.event_y.into());
                self.dirty = true;
            }
            Event::KeyPress(e) => {
                if let Some(symbol) = self.symbol(&e) {
                    let has = |m: ModMask| u16::from(e.state) & u16::from(m) != 0;
                    self.key(symbol, has(ModMask::CONTROL), has(ModMask::SHIFT), has(ModMask::M1));
                    self.dirty = true;
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn present(&mut self) -> Res<()> {
        self.draw();
        self.dirty = false;
        let full = Rect::new(0, 0, self.canvas.w, self.canvas.h);
        let area = match &self.shown {
            Some(old) if old.w == self.canvas.w && old.h == self.canvas.h => self.canvas.changed(old),
            _ => Some(full),
        };
        if let Some(r) = area {
            self.x.put(self.win, &self.canvas, r)?;
            self.shown = Some(self.canvas.clone());
        }
        Ok(())
    }

    // ----- what the servers answered -----

    fn current(&self) -> Option<&Folder> {
        self.folders.get(self.folder)
    }

    fn here(&self, raw: &str) -> bool {
        self.current().is_some_and(|f| f.raw == raw)
    }

    fn error(&mut self, text: &str) {
        let title = tr("Gagal", "Failed");
        self.modal = Some(Modal::Message(Box::new(MessageBox::message(title, text)), Then::Nothing));
    }

    fn receive(&mut self, reply: Reply) {
        if let Reply::Picture { batch, index, data } = reply {
            return self.picture(batch, index, data);
        }
        self.pending = self.pending.saturating_sub(1);
        self.dirty = true;
        match reply {
            Reply::Connected(folders) => {
                self.connecting = self.connecting.saturating_sub(1);
                // The answer for an account that has been left again.
                if self.connecting > 0 {
                    return;
                }
                self.connected = true;
                self.folders = folders;
                self.folder = 0;
                self.folder_top = 0;
                self.clear_list();
                self.screen = Screen::Main;
                self.get();
            }
            Reply::Listed { folder, total, mut rows } => {
                if !self.here(&folder) {
                    return;
                }
                let keep = self.selected.and_then(|i| self.rows.get(i)).map(|r| r.uid);
                // Older pages that were asked for stay.
                if let Some(oldest) = rows.last().map(|r| r.uid) {
                    rows.extend(self.rows.drain(..).filter(|r| r.uid < oldest));
                }
                self.total = total;
                self.rows = rows;
                self.selected = keep.and_then(|uid| self.rows.iter().position(|r| r.uid == uid));
                if self.selected.is_none() {
                    self.letter = None;
                }
                self.note.clear();
            }
            Reply::Older { folder, total, rows } => {
                if self.here(&folder) {
                    self.total = total;
                    for row in rows {
                        if !self.rows.iter().any(|r| r.uid == row.uid) {
                            self.rows.push(row);
                        }
                    }
                }
            }
            Reply::Picture { .. } => {}
            Reply::Opened { folder, uid, letter, page } => {
                let wanted = self.selected.and_then(|i| self.rows.get(i)).map(|r| r.uid) == Some(uid);
                if !self.here(&folder) || !wanted {
                    return;
                }
                if let Some(row) = self.selected.and_then(|i| self.rows.get_mut(i)) {
                    row.seen = true;
                }
                self.body = Editor::new(letter.text.clone(), true);
                self.letter = Some((uid, letter));
                self.show_page(page.map(Web::new));
            }
            Reply::Unread { folder, uid } => {
                if self.here(&folder) {
                    if let Some(row) = self.rows.iter_mut().find(|r| r.uid == uid) {
                        row.seen = false;
                    }
                }
            }
            Reply::Deleted { folder, uid } => {
                if !self.here(&folder) {
                    return;
                }
                if let Some(at) = self.rows.iter().position(|r| r.uid == uid) {
                    let was = self.selected;
                    self.rows.remove(at);
                    self.total = self.total.saturating_sub(1);
                    self.selected = None;
                    match was {
                        Some(s) if s == at && !self.rows.is_empty() => self.select(at.min(self.rows.len() - 1), false),
                        Some(s) if s == at => self.letter = None,
                        Some(s) => self.selected = Some(if s > at { s - 1 } else { s }),
                        None => {}
                    }
                }
            }
            Reply::Sent(warning) => {
                self.compose = None;
                self.screen = Screen::Main;
                self.note = tr("Pesan terkirim.", "Message sent.").into();
                if let Some(w) = warning {
                    let text = format!("{} {w}", tr("Pesan terkirim, tetapi salinannya tidak tersimpan:", "Sent, but no copy was kept:"));
                    self.error(&text);
                }
                if self.current().is_some_and(|f| f.role == Role::Sent) {
                    self.get();
                }
            }
            Reply::Failed { connecting, sending, error } => {
                if connecting {
                    self.connecting = self.connecting.saturating_sub(1);
                    if self.connecting > 0 {
                        return;
                    }
                }
                if let Some(c) = &mut self.compose {
                    c.sending = c.sending && !sending;
                }
                if connecting {
                    self.connected = false;
                    self.screen = Screen::Setup;
                    self.setup = Setup::new(&self.account, !self.account.forget);
                }
                self.note = error.clone();
                if !std::mem::take(&mut self.quiet) {
                    self.error(&error);
                }
            }
        }
    }

    // ----- actions -----

    fn clear_list(&mut self) {
        self.rows.clear();
        self.total = 0;
        self.selected = None;
        self.list_top = 0;
        self.letter = None;
        self.show_page(None);
        self.fetch_at = None;
    }

    fn get(&mut self) {
        self.refresh_at = Instant::now() + REFRESH;
        if let Some(f) = self.current() {
            let raw = f.raw.clone();
            self.send(Job::Open(raw));
        }
    }

    fn open_folder(&mut self, i: usize) {
        if i < self.folders.len() {
            self.folder = i;
            self.clear_list();
            self.note.clear();
            self.get();
        }
    }

    fn select(&mut self, i: usize, now: bool) {
        if i >= self.rows.len() {
            return;
        }
        if self.selected != Some(i) {
            self.selected = Some(i);
            self.letter = None;
        }
        let visible = self.list_visible();
        self.list_top = self.list_top.min(i).max((i + 1).saturating_sub(visible.max(1)));
        if now {
            self.fetch_at = None;
            self.open_selected();
        } else {
            self.fetch_at = Some(Instant::now() + Duration::from_millis(450));
        }
    }

    fn open_selected(&mut self) {
        let Some(row) = self.selected.and_then(|i| self.rows.get(i)) else { return };
        if self.letter.as_ref().is_some_and(|l| l.0 == row.uid) {
            return;
        }
        let (uid, size) = (row.uid, row.size);
        if let Some(folder) = self.current().map(|f| f.raw.clone()) {
            let width = self.text_inner().w;
            self.send(Job::Fetch { folder, uid, size, width });
        }
    }

    fn start_compose(&mut self, how: C) {
        let mut fields: [TextField; 4] = Default::default();
        let mut text = String::new();
        let mut attachments = Vec::new();
        let (mut in_reply_to, mut references, mut answers) = (String::new(), Vec::new(), None);
        let english = tr("id", "en") == "en";
        if how != C::New {
            let Some((uid, l)) = &self.letter else { return };
            let subject = |prefix: &str| {
                if l.subject.to_ascii_lowercase().starts_with(&prefix.to_ascii_lowercase()) {
                    l.subject.clone()
                } else {
                    format!("{prefix} {}", l.subject)
                }
            };
            if how == C::Forward {
                fields[3].set(subject("Fwd:"));
                let from = l.from.first().map(mail::shown).unwrap_or_default();
                let to: Vec<String> = l.to.iter().map(mail::shown).collect();
                text = format!(
                    "\n\n---------- {} ----------\n{}: {from}\n{}: {}\n{}: {}\n{}: {}\n\n{}",
                    tr("Pesan diteruskan", "Forwarded message"),
                    tr("Dari", "From"),
                    tr("Tanggal", "Date"),
                    l.date,
                    tr("Subjek", "Subject"),
                    l.subject,
                    tr("Kepada", "To"),
                    to.join(", "),
                    l.text
                );
                attachments = l
                    .attachments
                    .iter()
                    .map(|a| Attachment { name: a.name.clone(), kind: a.kind.clone(), data: a.data.clone() })
                    .collect();
            } else {
                fields[3].set(subject("Re:"));
                let me = |p: &(String, String)| p.1.eq_ignore_ascii_case(&self.account.email);
                let mut to = if l.reply_to.is_empty() { l.from.clone() } else { l.reply_to.clone() };
                // Answering one's own message goes to the people it was sent to.
                if to.iter().all(me) {
                    to = l.to.clone();
                }
                let mut cc = Vec::new();
                if how == C::ReplyAll {
                    for p in l.to.iter().chain(&l.cc) {
                        if !me(p) && !to.iter().chain(&cc).any(|q: &(String, String)| q.1.eq_ignore_ascii_case(&p.1)) {
                            cc.push(p.clone());
                        }
                    }
                }
                fields[0].set(to.iter().map(mail::field).collect::<Vec<_>>().join(", "));
                fields[1].set(cc.iter().map(mail::field).collect::<Vec<_>>().join(", "));
                text = mail::quote(l, english);
                in_reply_to = l.id.clone();
                references = l.references.clone();
                answers = self.current().map(|f| (f.raw.clone(), *uid));
            }
        }
        for f in &mut fields {
            f.move_to(f.text().len(), false);
        }
        let focus = if fields[0].text().is_empty() { 0 } else { 4 };
        let mut c = Compose {
            fields,
            body: Editor::new(text, false),
            focus,
            attachments,
            in_reply_to,
            references,
            answers,
            sending: false,
            before: Default::default(),
        };
        c.before = c.fingerprint();
        self.compose = Some(c);
        self.screen = Screen::Compose;
        self.note.clear();
    }

    fn send_message(&mut self) {
        let Some(c) = &self.compose else { return };
        if c.sending {
            return;
        }
        let mut lists = Vec::new();
        for f in &c.fields[..3] {
            match mail::addresses(f.text()) {
                Ok(list) => lists.push(list),
                Err(bad) => {
                    let text = format!("{}: {bad}", tr("Alamat tidak sah", "Not a mail address"));
                    return self.error(&text);
                }
            }
        }
        let recipients: Vec<String> = lists.iter().flatten().map(|p| p.1.clone()).collect();
        if recipients.is_empty() {
            return self.error(tr("Isi dulu alamat penerima.", "Enter a recipient first."));
        }
        let built = mail::build(&mail::Outgoing {
            from: (&self.account.name, &self.account.email),
            to: &lists[0],
            cc: &lists[1],
            subject: c.fields[3].text(),
            text: c.body.text(),
            in_reply_to: &c.in_reply_to,
            references: &c.references,
            attachments: &c.attachments,
        });
        let raw = match built {
            Ok(raw) => raw,
            Err(e) => return self.error(&e.to_string()),
        };
        let draft = Draft {
            raw,
            from: self.account.email.clone(),
            to: recipients,
            sent: folder_of(&self.folders, Role::Sent),
            answers: c.answers.clone(),
        };
        if let Some(c) = &mut self.compose {
            c.sending = true;
        }
        self.send(Job::Send(Box::new(draft)));
    }

    fn unsaved(&self) -> bool {
        self.compose.as_ref().is_some_and(|c| c.fingerprint() != c.before)
    }

    fn delete(&mut self) {
        let Some(row) = self.selected.and_then(|i| self.rows.get(i)) else { return };
        let uid = row.uid;
        let Some(f) = self.current() else { return };
        let (folder, role) = (f.raw.clone(), f.role);
        let trash = folder_of(&self.folders, Role::Trash).filter(|_| role != Role::Trash);
        self.send(Job::Delete { folder, uid, trash });
    }

    fn command(&mut self, cmd: C) {
        if cmd != C::Quit && !self.enabled(cmd) {
            return;
        }
        match cmd {
            C::Account => {
                self.setup = Setup::new(&self.account, !self.account.forget);
                self.screen = Screen::Setup;
            }
            C::AddAccount => {
                self.setup = Setup::new(&Account::default(), true);
                self.setup.adding = true;
                self.screen = Screen::Setup;
            }
            C::RemoveAccount => {
                let question = tr("Hapus akun ini dari Ruztpi Mail? Surat di server tidak terhapus.", "Remove this account from Ruztpi Mail? The mail stays on the server.");
                let text = format!("{}\n\n{question}", self.account.email);
                self.modal = Some(Modal::Message(Box::new(MessageBox::confirm(TITLE, &text)), Then::RemoveAccount));
            }
            C::SaveAttachment => self.save_attachment(0),
            C::Quit => {
                if self.unsaved() {
                    let text = tr("Pesan yang sedang ditulis akan hilang. Keluar?", "The message being written will be lost. Exit?");
                    self.modal = Some(Modal::Message(Box::new(MessageBox::confirm(TITLE, text)), Then::Quit));
                } else {
                    self.quit = true;
                }
            }
            C::Get => self.get(),
            C::New | C::Reply | C::ReplyAll | C::Forward => self.start_compose(cmd),
            C::Delete => {
                let role = self.current().map(|f| f.role);
                if role == Some(Role::Trash) || folder_of(&self.folders, Role::Trash).is_none() {
                    let text = tr("Hapus pesan ini untuk selamanya?", "Delete this message for good?");
                    self.modal = Some(Modal::Message(Box::new(MessageBox::confirm(TITLE, text)), Then::Delete));
                } else {
                    self.delete();
                }
            }
            C::Unread => {
                let uid = self.selected.and_then(|i| self.rows.get(i)).map(|r| r.uid);
                if let (Some(uid), Some(folder)) = (uid, self.current().map(|f| f.raw.clone())) {
                    self.send(Job::Unread { folder, uid });
                }
            }
            C::Older => {
                if let Some(folder) = self.current().map(|f| f.raw.clone()) {
                    let shown = self.rows.len() as u32;
                    self.send(Job::Older { folder, shown });
                }
            }
            C::Plain => {
                self.plain = !self.plain;
                self.hover = None;
            }
            C::Pictures => self.load_pictures(),
            C::Send => self.send_message(),
            C::Attach => {
                let d = FileDialog::open(home());
                self.modal = Some(Modal::File(Box::new(d), Purpose::Attach));
            }
            C::Discard => {
                if self.unsaved() {
                    let text = tr("Buang pesan yang sedang ditulis?", "Discard the message?");
                    self.modal = Some(Modal::Message(Box::new(MessageBox::confirm(TITLE, text)), Then::Discard));
                } else {
                    self.discard();
                }
            }
            C::About => {
                let version = concat!("rmail ", env!("CARGO_PKG_VERSION"));
                let lines = [version, tr("Email ringan untuk Raspberry Pi 1.", "Light mail for the Raspberry Pi 1.")];
                let about = MessageBox::about(tr("Tentang", "About"), &lines, &crate::ICON);
                self.modal = Some(Modal::Message(Box::new(about), Then::Nothing));
            }
        }
    }

    fn discard(&mut self) {
        self.compose = None;
        self.screen = if self.connected { Screen::Main } else { Screen::Setup };
    }

    fn answered(&mut self, then: Then, answer: Answer) {
        if answer != Answer::Yes {
            return;
        }
        match then {
            Then::Delete => self.delete(),
            Then::RemoveAccount => {
                self.accounts.remove_current();
                if let Err(e) = self.accounts.save() {
                    self.error(&format!("{}: {e}", account::path().display()));
                }
                self.account = self.accounts.now();
                self.connect();
            }
            Then::Discard => self.discard(),
            Then::Quit => self.quit = true,
            Then::Browse(address) => {
                if let Err(e) = remote::browse(&address) {
                    self.error(&e.to_string());
                }
            }
            Then::Nothing => {}
        }
    }

    fn save_attachment(&mut self, i: usize) {
        let Some(a) = self.letter.as_ref().and_then(|l| l.1.attachments.get(i)) else { return };
        let d = FileDialog::save(home(), &a.name);
        self.modal = Some(Modal::File(Box::new(d), Purpose::Save(i)));
    }

    fn file_chosen(&mut self, purpose: Purpose, path: PathBuf) {
        match purpose {
            Purpose::Save(i) => {
                let Some(a) = self.letter.as_ref().and_then(|l| l.1.attachments.get(i)) else { return };
                match std::fs::write(&path, &a.data) {
                    Ok(()) => self.note = format!("{}: {}", tr("Disimpan", "Saved"), path.display()),
                    Err(e) => self.error(&e.to_string()),
                }
            }
            Purpose::Attach => {
                let Some(c) = &mut self.compose else { return };
                let used: usize = c.attachments.iter().map(|a| a.data.len()).sum();
                let size = std::fs::metadata(&path).map(|m| (m.is_file(), m.len() as usize));
                let data = match size {
                    Ok((true, n)) if used + n <= MAX_ATTACHED => std::fs::read(&path),
                    Ok((true, _)) => {
                        return self.error(tr("Lampiran terlalu besar (batas 15 MB).", "Attachments are too big (15 MB limit)."))
                    }
                    Ok(_) => return,
                    Err(e) => Err(e),
                };
                match data {
                    Ok(data) => {
                        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                        let kind = kind_of(&name).to_string();
                        c.attachments.push(Attachment { name, kind, data });
                    }
                    Err(e) => self.error(&e.to_string()),
                }
            }
        }
    }

    fn sign_in(&mut self) {
        self.setup.suggest();
        let a = self.setup.account();
        let email = mail::addresses(&a.email).is_ok_and(|l| l.len() == 1 && l[0].1 == a.email);
        if !email {
            return self.error(tr("Isi alamat email dengan benar.", "Enter a valid email address."));
        }
        if !a.complete() || a.imap_port == 0 || a.smtp_port == 0 {
            return self.error(tr("Kata sandi, server, dan port harus diisi.", "Password, servers and ports are needed."));
        }
        let at = (!self.setup.adding && !self.accounts.list.is_empty()).then_some(self.accounts.current);
        self.accounts.put(at, a.clone());
        // Its place in the list from now on, should the sign-in fail and be tried again.
        self.setup.adding = false;
        if let Err(e) = self.accounts.save() {
            return self.error(&format!("{}: {e}", account::path().display()));
        }
        self.account = a;
        self.connect();
    }

    /// Forgets what is shown and signs in to the current account.
    fn connect(&mut self) {
        self.connected = false;
        self.folders.clear();
        self.folder = 0;
        self.folder_top = 0;
        self.clear_list();
        self.screen = Screen::Main;
        self.note.clear();
        self.connecting += 1;
        self.send(Job::Connect(self.account.clone()));
    }

    /// Another account was clicked in the folder pane.
    fn switch_account(&mut self, i: usize) {
        if i >= self.accounts.list.len() || (i == self.accounts.current && (self.connected || self.connecting > 0)) {
            return;
        }
        self.accounts.current = i;
        // Only remembers which one to open next time: no reason to stop if it fails.
        let _ = self.accounts.save();
        self.account = self.accounts.now();
        if self.account.complete() {
            self.connect();
        } else {
            // The password is not kept: ask for it.
            self.connected = false;
            self.folders.clear();
            self.clear_list();
            self.note.clear();
            self.setup = Setup::new(&self.account, false);
            self.screen = Screen::Setup;
        }
    }

    /// The lines of the folder pane: with several accounts, each of them, and the folders under
    /// the one in use.
    fn side(&self) -> Vec<Side> {
        let folders = (0..self.folders.len()).map(Side::Folder);
        if self.accounts.list.len() < 2 {
            return folders.collect();
        }
        let now = self.accounts.current;
        let accounts = |r: std::ops::Range<usize>| r.map(Side::Account);
        accounts(0..now + 1).chain(folders).chain(accounts(now + 1..self.accounts.list.len())).collect()
    }

    fn enabled(&self, command: C) -> bool {
        let main = self.screen == Screen::Main && self.connected;
        let compose = self.screen == Screen::Compose && self.compose.as_ref().is_some_and(|c| !c.sending);
        let selected = main && self.selected.is_some();
        let open = main && self.letter.is_some();
        match command {
            C::Account => self.screen == Screen::Main && self.pending == 0,
            C::AddAccount => self.screen == Screen::Main && !self.accounts.list.is_empty(),
            C::RemoveAccount => self.screen == Screen::Main && self.pending == 0 && self.accounts.list.len() > 1,
            C::SaveAttachment => main && self.letter.as_ref().is_some_and(|l| !l.1.attachments.is_empty()),
            C::Quit | C::About => true,
            C::Get => main,
            C::New => main,
            C::Reply | C::ReplyAll | C::Forward => open,
            C::Delete | C::Unread => selected,
            C::Older => main && (self.rows.len() as u32) < self.total,
            C::Plain => open && self.web.is_some(),
            C::Pictures => self.html_shown() && self.web.as_ref().is_some_and(|w| !w.remote.is_empty()),
            C::Send | C::Attach | C::Discard => compose,
        }
    }

    fn state(&self) -> Enabled {
        let enabled = ALL.iter().filter(|&&c| self.enabled(c)).fold(0, |m, &c| m | 1 << c as u32);
        Enabled(enabled, self.plain)
    }

    // ----- where things are -----

    fn work(&self) -> Rect {
        Chrome::workspace(self.canvas.w, self.canvas.h, &Enabled(0, false))
    }

    fn folders_rect(&self) -> Rect {
        let w = self.work();
        Rect::new(2, w.y + 2, FOLDERS_W, w.h - 3)
    }

    fn list_rect(&self) -> Rect {
        let w = self.work();
        let x = FOLDERS_W + 6;
        Rect::new(x, w.y + 2, w.w - x - 2, (w.h * 2 / 5).max(HEAD + 4 * ROW + 4))
    }

    fn list_visible(&self) -> usize {
        ((self.list_rect().h - HEAD - 4) / ROW).max(0) as usize
    }

    fn list_scroll(&self) -> ScrollBar {
        let r = self.list_rect();
        let rect = Rect::new(r.x + r.w - 2 - BAR, r.y + 2, BAR, r.h - 4);
        let page = self.list_visible() as i32;
        ScrollBar { rect, vertical: true, total: self.rows.len() as i32, page, pos: self.list_top as i32 }
    }

    fn header_rect(&self) -> Rect {
        let l = self.list_rect();
        let lines = if self.letter.as_ref().is_some_and(|l| !l.1.attachments.is_empty()) { 4 } else { 3 };
        let bar = if self.pictures_offered() { PICTURES_H } else { 0 };
        Rect::new(l.x, l.y + l.h + 3, l.w, lines * 17 + 6 + i32::from(lines == 4) * 4 + bar)
    }

    /// The field with the message text, or the one being written.
    fn text_rect(&self) -> Rect {
        let w = self.work();
        if self.screen == Screen::Compose {
            let top = w.y + 6 + 4 * 25 + 24;
            return Rect::new(4, top, w.w - 8, (w.y + w.h - top - 2).max(20));
        }
        let h = self.header_rect();
        Rect::new(h.x, h.y + h.h + 2, h.w, (w.y + w.h - h.y - h.h - 3).max(20))
    }

    /// Where the lines of text go inside [`Self::text_rect`].
    fn text_inner(&self) -> Rect {
        let r = self.text_rect();
        Rect::new(r.x + 6, r.y + 4, r.w - BAR - 14, r.h - 7)
    }

    fn text_visible(&self) -> usize {
        (self.text_inner().h / TEXT_ROW).max(1) as usize
    }

    fn editor(&mut self) -> &mut Editor {
        match (&mut self.compose, self.screen) {
            (Some(c), Screen::Compose) => &mut c.body,
            _ => &mut self.body,
        }
    }

    fn text_scroll(&mut self) -> ScrollBar {
        let r = self.text_rect();
        if self.html_shown() {
            let (total, page) = self.fit_page();
            let pos = self.web.as_ref().map_or(0, |w| w.scroll);
            let rect = Rect::new(r.x + r.w - 2 - BAR, r.y + 2, BAR, r.h - 4);
            return ScrollBar { rect, vertical: true, total, page, pos };
        }
        let page = self.text_visible() as i32;
        let width = self.text_inner().w;
        let rect = Rect::new(r.x + r.w - 2 - BAR, r.y + 2, BAR, r.h - 4);
        let shown = self.screen == Screen::Compose || self.letter.is_some();
        let (e, f) = match (&mut self.compose, self.screen) {
            (Some(c), Screen::Compose) => (&mut c.body, &mut self.f),
            _ => (&mut self.body, &mut self.f),
        };
        e.layout(f, width);
        let total = if shown { e.lines() as i32 } else { 0 };
        ScrollBar { rect, vertical: true, total: total.max(e.top as i32 + page), page, pos: e.top as i32 }
    }

    /// The buttons of the attachments, in the header of a message or above a new one.
    fn attachment_rects(&mut self) -> Vec<(Rect, String)> {
        let (names, mut x, y, right) = match (self.screen, &self.compose, &self.letter) {
            (Screen::Compose, Some(c), _) => {
                let w = self.work();
                let names: Vec<String> = c.attachments.iter().map(|a| format!("{}  x", a.name)).collect();
                (names, 90, w.y + 6 + 4 * 25, w.w - 4)
            }
            (Screen::Main, _, Some((_, l))) => {
                let h = self.header_rect();
                let names: Vec<String> = l.attachments.iter().map(|a| format!("{} ({})", a.name, size(a.data.len()))).collect();
                (names, h.x + 70, h.y + 3 * 17 + 6, h.x + h.w - 4)
            }
            _ => return Vec::new(),
        };
        let count = names.len();
        let mut out = Vec::new();
        for (i, name) in names.into_iter().enumerate() {
            let w = (self.f.width(&name) + 14).min(220);
            // What does not fit is counted; the menu saves the first one.
            if x + w > right - if i + 1 < count { 40 } else { 0 } {
                break;
            }
            out.push((Rect::new(x, y, w, 20), name));
            x += w + 4;
        }
        out
    }

    fn setup_rect(&self) -> Rect {
        let w = self.work();
        let (pw, ph) = (470.min(w.w), 318);
        Rect::new((w.w - pw) / 2, w.y + ((w.h - ph) / 2).max(0), pw, ph)
    }

    fn setup_field(&self, i: usize) -> Rect {
        let p = self.setup_rect();
        Rect::new(p.x + 140, p.y + 34 + i as i32 * 25, p.w - 156, 21)
    }

    /// The check box, the sign-in button and the cancel button.
    fn setup_buttons(&self) -> [Rect; 3] {
        let p = self.setup_rect();
        let y = p.y + 34 + 8 * 25;
        [
            Rect::new(p.x + 140, y + 2, 180, 16),
            Rect::new(p.x + p.w - 196, y + 50, 86, 24),
            Rect::new(p.x + p.w - 102, y + 50, 86, 24),
        ]
    }

    fn compose_field(&self, i: usize) -> Rect {
        let w = self.work();
        Rect::new(90, w.y + 6 + i as i32 * 25, w.w - 94, 21)
    }

    /// Rectangle of the contents of the open dialog; a frame and title are drawn around it.
    fn modal_rect(&self) -> Option<Rect> {
        let (w, h) = match self.modal.as_ref()? {
            Modal::Message(m, _) => m.size(),
            Modal::File(..) => (ruztpi_dialog::WIDTH, ruztpi_dialog::HEIGHT),
        };
        Some(Rect::new((self.canvas.w - w) / 2, ((self.canvas.h - h) / 2).max(24), w, h))
    }

    // ----- the HTML view -----

    fn html_shown(&self) -> bool {
        self.screen == Screen::Main && !self.plain && self.web.is_some() && self.letter.is_some() && self.page_fonts.is_some()
    }

    fn show_page(&mut self, web: Option<Web>) {
        self.web = web;
        self.hover = None;
        // Pictures still on their way belong to the message that was open before.
        self.batch = self.batch.wrapping_add(1);
    }

    /// Where the page is drawn inside [`Self::text_rect`].
    fn page_view(&self) -> Rect {
        let r = self.text_rect();
        Rect::new(r.x + 2, r.y + 2, r.w - 4 - BAR, r.h - 4)
    }

    /// Lays the page out for the present width; returns its height and that of the view.
    fn fit_page(&mut self) -> (i32, i32) {
        let view = self.page_view();
        let (Some(web), Some(fonts)) = (&mut self.web, &mut self.page_fonts) else { return (0, view.h) };
        web.view.layout(fonts, view.w, 1.0);
        let height = web.view.height();
        web.scroll = web.scroll.clamp(0, (height - view.h).max(0));
        (height.max(view.h), view.h)
    }

    fn scroll_text(&mut self, top: i32) {
        if !self.html_shown() {
            self.editor().top = top.max(0) as usize;
            return;
        }
        let (height, page) = self.fit_page();
        if let Some(web) = &mut self.web {
            web.scroll = top.clamp(0, (height - page).max(0));
        }
        self.hover = None;
        self.dirty = true;
    }

    fn pictures_offered(&self) -> bool {
        self.html_shown() && self.web.as_ref().is_some_and(|w| !w.remote.is_empty())
    }

    fn pictures_button(&self) -> Rect {
        let h = self.header_rect();
        Rect::new(h.x + h.w - 134, h.y + h.h - PICTURES_H, 128, 20)
    }

    fn load_pictures(&mut self) {
        let Some(web) = &mut self.web else { return };
        let list = std::mem::take(&mut web.remote);
        if let Ok(wake) = self.pictures.1.try_clone() {
            worker::pictures(self.batch, list, self.pictures.0.clone(), wake);
        }
    }

    fn picture(&mut self, batch: u32, index: usize, data: Option<Vec<u8>>) {
        if batch != self.batch {
            return;
        }
        if let (Some(web), Some(data)) = (&mut self.web, data) {
            if web.view.set_image(index, &data).is_ok() {
                self.dirty = true;
            }
        }
    }

    fn link_under(&mut self, x: i32, y: i32) -> Option<String> {
        let view = self.page_view();
        if !self.html_shown() || !view.contains(x, y) || self.modal.is_some() {
            return None;
        }
        self.fit_page();
        let web = self.web.as_ref()?;
        web.view.link_at(x - view.x, y - view.y + web.scroll).map(str::to_string)
    }

    /// A link of the message was clicked.
    fn follow(&mut self, address: &str) {
        if let Some(name) = address.strip_prefix("about:blank#") {
            if let Some(top) = self.web.as_ref().and_then(|w| w.view.anchor(name)) {
                self.scroll_text(top);
            }
            return;
        }
        let lower = address.to_ascii_lowercase();
        if lower.starts_with("mailto:") {
            let (to, query) = address[7..].split_once('?').unwrap_or((&address[7..], ""));
            let to = mail::clean(&web::unescape(to));
            let subject = query.split('&').find_map(|p| p.strip_prefix("subject=")).map(web::unescape);
            self.start_compose(C::New);
            if let Some(c) = &mut self.compose {
                set_field(&mut c.fields[0], to);
                set_field(&mut c.fields[3], mail::clean(&subject.unwrap_or_default()));
                c.before = c.fingerprint();
            }
        } else if lower.starts_with("https://") || lower.starts_with("http://") {
            // The words of a link can say one thing and lead to another: show where it goes.
            let question = tr("Buka tautan ini di peramban?", "Open this link in the browser?");
            let text = format!("{question}\n\n{}", broken(address));
            self.modal = Some(Modal::Message(Box::new(MessageBox::confirm(TITLE, &text)), Then::Browse(address.to_string())));
        } else {
            self.note = tr("Jenis tautan ini tidak didukung.", "This kind of link is not supported.").to_string();
        }
    }

    // ----- input -----

    fn press(&mut self, x: i32, y: i32, shift: bool) {
        let double = self.last_click.0.elapsed() < Duration::from_millis(400)
            && (self.last_click.1 - x).abs() < 4
            && (self.last_click.2 - y).abs() < 4;
        self.last_click = (Instant::now(), x, y);
        if let Some(r) = self.modal_rect() {
            let outcome = match &mut self.modal {
                Some(Modal::Message(m, _)) => return m.press(x - r.x, y - r.y),
                Some(Modal::File(d, _)) => d.press(x - r.x, y - r.y, double),
                None => return,
            };
            return self.file_outcome(outcome);
        }
        let state = self.state();
        match self.chrome.press(&mut self.f, &state, self.canvas.w, x, y) {
            Hit::Run(c) => return self.command(c),
            Hit::Used => return,
            Hit::Outside => {}
        }
        match self.screen {
            Screen::Setup => self.press_setup(x, y, shift),
            Screen::Main => self.press_main(x, y, shift),
            Screen::Compose => self.press_compose(x, y, shift, double),
        }
    }

    /// There is mail or a list of accounts to go back to.
    fn can_leave_setup(&self) -> bool {
        self.connected || self.accounts.list.len() > 1
    }

    fn press_setup(&mut self, x: i32, y: i32, shift: bool) {
        for i in 0..8 {
            let r = self.setup_field(i);
            if r.contains(x, y) {
                if self.setup.focus == 1 && i != 1 {
                    self.setup.suggest();
                }
                self.setup.focus = i;
                let at = index_at(&mut self.f, &self.setup.fields[i], r, x, i == PASSWORD);
                self.setup.fields[i].move_to(at, shift);
                self.drag = Drag::Field;
                return;
            }
        }
        let [remember, ok, cancel] = self.setup_buttons();
        if remember.contains(x, y) {
            self.setup.remember = !self.setup.remember;
        } else if ok.contains(x, y) {
            self.sign_in();
        } else if cancel.contains(x, y) {
            if self.can_leave_setup() {
                self.screen = Screen::Main;
            } else {
                self.quit = true;
            }
        }
    }

    fn press_scroll(&mut self, x: i32, y: i32) -> bool {
        let text = self.text_scroll();
        if let Some(part) = text.hit(x, y) {
            if part == Part::Thumb {
                self.drag = Drag::Text(text.grab(x, y));
            } else {
                let step = if self.html_shown() { PAGE_STEP } else { 1 };
                let top = text.stepped(part, step);
                self.scroll_text(top);
            }
            return true;
        }
        if self.screen != Screen::Main {
            return false;
        }
        let list = self.list_scroll();
        let Some(part) = list.hit(x, y) else { return false };
        if part == Part::Thumb {
            self.drag = Drag::List(list.grab(x, y));
        } else {
            self.list_top = list.stepped(part, 1) as usize;
        }
        true
    }

    fn press_main(&mut self, x: i32, y: i32, shift: bool) {
        if self.press_scroll(x, y) {
            return;
        }
        let folders = self.folders_rect();
        if folders.contains(x, y) {
            let i = self.folder_top + ((y - folders.y - 2).max(0) / ROW) as usize;
            match self.side().get(i) {
                Some(&Side::Folder(n)) => self.open_folder(n),
                Some(&Side::Account(n)) => self.switch_account(n),
                None => {}
            }
            return;
        }
        let list = self.list_rect();
        if list.contains(x, y) {
            let row = y - list.y - 2 - HEAD;
            if row >= 0 {
                self.select(self.list_top + (row / ROW) as usize, true);
            }
            return;
        }
        if let Some(i) = self.attachment_rects().iter().position(|a| a.0.contains(x, y)) {
            return self.save_attachment(i);
        }
        if self.html_shown() {
            if self.pictures_offered() && self.pictures_button().contains(x, y) {
                self.load_pictures();
            } else if let Some(address) = self.link_under(x, y) {
                self.follow(&address);
            }
            return;
        }
        if self.text_rect().contains(x, y) && self.letter.is_some() {
            let r = self.text_inner();
            self.body.point(&mut self.f, x - r.x, y - r.y, shift);
            self.drag = Drag::Select;
        }
    }

    fn press_compose(&mut self, x: i32, y: i32, shift: bool, double: bool) {
        if self.compose.as_ref().is_some_and(|c| c.sending) || self.press_scroll(x, y) {
            return;
        }
        for i in 0..4 {
            let r = self.compose_field(i);
            if r.contains(x, y) {
                let Some(c) = &mut self.compose else { return };
                c.focus = i;
                let at = index_at(&mut self.f, &c.fields[i], r, x, false);
                c.fields[i].move_to(at, shift);
                if double {
                    c.fields[i].select_all();
                }
                self.drag = Drag::Field;
                return;
            }
        }
        let attached = self.attachment_rects().iter().position(|a| a.0.contains(x, y));
        let (text, inner) = (self.text_rect(), self.text_inner());
        let Some(c) = &mut self.compose else { return };
        if let Some(i) = attached {
            c.attachments.remove(i);
        } else if text.contains(x, y) {
            c.focus = 4;
            c.body.point(&mut self.f, x - inner.x, y - inner.y, shift);
            self.drag = Drag::Select;
        }
    }

    fn motion(&mut self, x: i32, y: i32, state: KeyButMask) {
        let held = u16::from(state) & u16::from(KeyButMask::BUTTON1) != 0;
        if let Some(r) = self.modal_rect() {
            if let Some(Modal::File(d, _)) = &mut self.modal {
                if held {
                    d.motion(x - r.x, y - r.y);
                    self.dirty = true;
                }
            }
            return;
        }
        let top = ruztpi_ui::MENU_H + ruztpi_ui::TOOL_H;
        if self.chrome.open.is_some() || self.chrome.hint().is_some() || y < top + 6 {
            let state = self.state();
            self.chrome.motion(&mut self.f, &state, self.canvas.w, x, y);
            self.dirty = true;
        }
        if !held {
            let link = self.link_under(x, y);
            if link != self.hover {
                self.hover = link;
                self.dirty = true;
            }
            return;
        }
        match self.drag {
            Drag::None => return,
            Drag::List(grab) => self.list_top = self.list_scroll().dragged(x, y, grab) as usize,
            Drag::Text(grab) => {
                let top = self.text_scroll().dragged(x, y, grab);
                self.scroll_text(top);
            }
            Drag::Select => {
                let r = self.text_inner();
                let visible = self.text_visible();
                let (e, f) = match (&mut self.compose, self.screen) {
                    (Some(c), Screen::Compose) => (&mut c.body, &mut self.f),
                    _ => (&mut self.body, &mut self.f),
                };
                e.point(f, x - r.x, y - r.y, true);
                if y < r.y || y > r.y + r.h {
                    e.follow(f, visible);
                }
            }
            Drag::Field => {
                let (i, r) = match (self.screen, &self.compose) {
                    (Screen::Setup, _) => (self.setup.focus, self.setup_field(self.setup.focus)),
                    (Screen::Compose, Some(c)) if c.focus < 4 => (c.focus, self.compose_field(c.focus)),
                    _ => return,
                };
                let field = match (self.screen, &mut self.compose) {
                    (Screen::Compose, Some(c)) => &mut c.fields[i],
                    _ => &mut self.setup.fields[i],
                };
                let mask = self.screen == Screen::Setup && i == PASSWORD;
                let at = index_at(&mut self.f, field, r, x, mask);
                field.move_to(at, true);
            }
        }
        self.dirty = true;
    }

    fn release(&mut self, x: i32, y: i32) {
        self.drag = Drag::None;
        if let Some(r) = self.modal_rect() {
            match &mut self.modal {
                Some(Modal::Message(m, _)) => {
                    if let Some(answer) = m.release(x - r.x, y - r.y) {
                        if let Some(Modal::Message(_, then)) = self.modal.take() {
                            self.answered(then, answer);
                        }
                    }
                }
                Some(Modal::File(d, _)) => {
                    let o = d.release(x - r.x, y - r.y);
                    self.file_outcome(o);
                }
                None => {}
            }
            return;
        }
        let state = self.state();
        if let Hit::Run(c) = self.chrome.release(&mut self.f, &state, self.canvas.w, x, y) {
            self.command(c);
        }
    }

    fn file_outcome(&mut self, outcome: Outcome) {
        match outcome {
            Outcome::Accept(path) => {
                if let Some(Modal::File(_, purpose)) = self.modal.take() {
                    self.file_chosen(purpose, path);
                }
            }
            Outcome::Cancel => self.modal = None,
            Outcome::Stay => {}
        }
    }

    fn wheel(&mut self, x: i32, y: i32, down: bool) {
        if let Some(Modal::File(d, _)) = &mut self.modal {
            return d.wheel(down);
        }
        if self.modal.is_some() {
            return;
        }
        let step = |top: usize, max: usize| if down { (top + 3).min(max) } else { top.saturating_sub(3) };
        if self.screen == Screen::Main && self.folders_rect().contains(x, y) {
            let visible = ((self.folders_rect().h - 4) / ROW).max(1) as usize;
            self.folder_top = step(self.folder_top, self.side().len().saturating_sub(visible));
        } else if self.screen == Screen::Main && self.list_rect().contains(x, y) {
            self.list_top = step(self.list_top, self.rows.len().saturating_sub(self.list_visible()));
        } else if self.text_rect().contains(x, y) && self.html_shown() {
            let top = self.web.as_ref().map_or(0, |w| w.scroll);
            self.scroll_text(if down { top + PAGE_STEP } else { top - PAGE_STEP });
        } else if self.text_rect().contains(x, y) {
            let visible = self.text_visible();
            self.editor().wheel(down, visible);
        }
    }

    fn key(&mut self, symbol: u32, ctrl: bool, shift: bool, alt: bool) {
        if let Some(modal) = &mut self.modal {
            match modal {
                Modal::Message(m, _) => {
                    if let Some(answer) = m.key(symbol) {
                        if let Some(Modal::Message(_, then)) = self.modal.take() {
                            self.answered(then, answer);
                        }
                    }
                }
                Modal::File(d, _) => {
                    let o = d.key_with(symbol, ctrl || alt, shift);
                    self.file_outcome(o);
                }
            }
            return;
        }
        let state = self.state();
        match self.chrome.key(&state, symbol, alt) {
            Hit::Run(c) => return self.command(c),
            Hit::Used => return,
            Hit::Outside => {}
        }
        if ctrl {
            let cmd = match symbol {
                0x71 | 0x51 => Some(C::Quit),
                0x6e | 0x4e => Some(C::New),
                0x72 => Some(C::Reply),
                0x52 => Some(C::ReplyAll),
                0x6c | 0x4c => Some(C::Forward),
                0x73 | 0x53 => Some(C::SaveAttachment),
                0x75 | 0x55 if self.screen == Screen::Main => Some(C::Unread),
                0x74 | 0x54 if self.screen == Screen::Main => Some(C::Plain),
                0x67 | 0x47 if self.screen == Screen::Main => Some(C::Pictures),
                0xff0d | 0xff8d => Some(C::Send),
                _ => None,
            };
            if let Some(cmd) = cmd {
                return self.command(cmd);
            }
        }
        match self.screen {
            Screen::Setup => self.key_setup(symbol, ctrl, shift),
            Screen::Main => self.key_main(symbol, ctrl, shift),
            Screen::Compose => self.key_compose(symbol, ctrl, shift),
        }
    }

    fn key_setup(&mut self, symbol: u32, ctrl: bool, shift: bool) {
        let leave = self.can_leave_setup();
        let s = &mut self.setup;
        match symbol {
            0xff09 | 0xfe20 | 0xff54 | 0xff52 => {
                if s.focus == 1 {
                    s.suggest();
                }
                let back = symbol == 0xff52 || symbol == 0xfe20 || shift;
                s.focus = (s.focus + if back { 7 } else { 1 }) % 8;
                s.fields[s.focus].select_all();
            }
            0xff0d | 0xff8d => self.sign_in(),
            0xff1b if leave => self.screen = Screen::Main,
            // A password must not end up on the clipboard.
            0x63 | 0x43 | 0x78 | 0x58 | 0xff63 if ctrl && s.focus == PASSWORD => {}
            _ => {
                s.fields[s.focus].key(symbol, ctrl, shift);
            }
        }
    }

    fn key_main(&mut self, symbol: u32, ctrl: bool, shift: bool) {
        let last = self.rows.len().saturating_sub(1);
        let page = self.list_visible().saturating_sub(1).max(1);
        match (symbol, self.selected) {
            (0xffc2, _) => self.command(C::Get),
            (0xffff | 0xff9f, _) => self.command(C::Delete),
            (0xff54, s) => self.select(s.map_or(0, |i| (i + 1).min(last)), false),
            (0xff52, s) => self.select(s.map_or(0, |i| i.saturating_sub(1)), false),
            (0xff0d | 0xff8d, Some(_)) => self.open_selected(),
            // Space, Page Up and Page Down scroll the message; Home and End go along the list.
            (0xff50, _) => self.select(0, false),
            (0xff57, _) => self.select(last, false),
            (0xff55, s) if self.letter.is_none() => self.select(s.map_or(0, |i| i.saturating_sub(page)), false),
            (0xff56, s) if self.letter.is_none() => self.select(s.map_or(0, |i| (i + page).min(last)), false),
            (0x20 | 0xff55 | 0xff56, _) if self.html_shown() => {
                let (_, page) = self.fit_page();
                let up = symbol == 0xff55 || (symbol == 0x20 && shift);
                let top = self.web.as_ref().map_or(0, |w| w.scroll);
                self.scroll_text(top + if up { 16 - page } else { page - 16 });
            }
            _ if self.html_shown() => {}
            _ if self.letter.is_some() => {
                let visible = self.text_visible();
                self.body.key(&mut self.f, symbol, ctrl, shift, visible);
            }
            _ => {}
        }
    }

    fn key_compose(&mut self, symbol: u32, ctrl: bool, shift: bool) {
        let visible = self.text_visible();
        if symbol == 0xff1b {
            return self.command(C::Discard);
        }
        let Some(c) = &mut self.compose else { return };
        if c.sending {
            return;
        }
        match symbol {
            0xff09 | 0xfe20 => {
                c.focus = (c.focus + if shift || symbol == 0xfe20 { 4 } else { 1 }) % 5;
            }
            0xff0d | 0xff8d if c.focus < 4 => c.focus += 1,
            _ if c.focus < 4 => match c.fields[c.focus].key(symbol, ctrl, shift) {
                Edit::Ignored if symbol == 0xff54 => c.focus += 1,
                Edit::Ignored if symbol == 0xff52 => c.focus = c.focus.saturating_sub(1),
                _ => {}
            },
            _ => {
                c.body.key(&mut self.f, symbol, ctrl, shift, visible);
            }
        }
    }

    // ----- drawing -----

    fn status(&self) -> (String, String) {
        let left = if self.pending > 0 {
            if self.compose.as_ref().is_some_and(|c| c.sending) {
                tr("Mengirim pesan...", "Sending...").to_string()
            } else if !self.connected {
                tr("Menghubungi server...", "Connecting...").to_string()
            } else {
                tr("Mengambil dari server...", "Talking to the server...").to_string()
            }
        } else if !self.note.is_empty() {
            self.note.clone()
        } else if self.screen == Screen::Compose {
            format!("{} {}. {}", tr("Dari:", "From:"), self.account.email, tr("Ctrl+Enter mengirim.", "Ctrl+Enter sends."))
        } else {
            self.account.email.clone()
        };
        let right = match self.screen {
            Screen::Main if self.connected => format!("{} / {} {}", self.rows.len(), self.total, tr("pesan", "messages")),
            _ => String::new(),
        };
        match &self.hover {
            Some(address) if self.screen == Screen::Main => (mail::clean(address), right),
            _ => (left, right),
        }
    }

    fn draw(&mut self) {
        let (w, h) = (self.canvas.w, self.canvas.h);
        self.canvas.fill(Rect::new(0, 0, w, h), FACE);
        match self.screen {
            Screen::Setup => self.draw_setup(),
            Screen::Main => self.draw_main(),
            Screen::Compose => self.draw_compose(),
        }
        let (left, right) = self.status();
        let state = self.state();
        self.chrome.draw(&mut self.canvas, &mut self.f, &state, &[&left, &right]);
        self.draw_modal();
    }

    fn label(&mut self, x: i32, y: i32, text: &str, color: u32) {
        self.f.text(&mut self.canvas, x, y, text, color);
    }

    fn draw_setup(&mut self) {
        let p = self.setup_rect();
        self.canvas.raised(p);
        self.canvas.fill(Rect::new(p.x + 3, p.y + 3, p.w - 6, 19), HILITE);
        self.label(p.x + 8, p.y + 5, tr("Akun email (IMAP dan SMTP)", "Mail account (IMAP and SMTP)"), LIGHT);
        for (i, (id, en)) in LABELS.into_iter().enumerate() {
            let r = self.setup_field(i);
            self.label(p.x + 14, r.y + 3, tr(id, en), DARK);
            draw_field(&mut self.canvas, &mut self.f, r, &self.setup.fields[i], self.setup.focus == i, i == PASSWORD);
        }
        let [remember, ok, cancel] = self.setup_buttons();
        let box_ = Rect::new(remember.x, remember.y + 1, 13, 13);
        self.canvas.field(box_, LIGHT);
        if self.setup.remember {
            self.canvas.art(box_.x + 3, box_.y + 4, &ruztpi_icons::CHECK, |b| (b == b'#').then_some(DARK));
        }
        self.label(box_.x + 19, remember.y, tr("Ingat kata sandi", "Remember password"), DARK);
        let email = self.setup.fields[1].text().to_ascii_lowercase();
        let note = if ["@outlook.", "@hotmail.", "@live."].iter().any(|d| email.contains(d)) {
            tr("Outlook/Hotmail belum didukung.", "Outlook/Hotmail is not supported yet.")
        } else if email.contains("@gmail.") {
            tr("Gmail: pakai \"kata sandi aplikasi\".", "Gmail: use an \"app password\".")
        } else {
            tr("Nama pengguna boleh kosong.", "User name may stay empty.")
        };
        let note = self.f.fit(note, p.w - 156);
        self.label(p.x + 140, remember.y + 22, &note, SHADOW);
        button(&mut self.canvas, &mut self.f, ok, tr("Masuk", "Sign in"), false);
        let other = if self.can_leave_setup() { tr("Batal", "Cancel") } else { tr("Keluar", "Exit") };
        button(&mut self.canvas, &mut self.f, cancel, other, false);
    }

    fn draw_main(&mut self) {
        let r = self.folders_rect();
        self.canvas.field(r, LIGHT);
        let visible = ((r.h - 4) / ROW).max(0) as usize;
        let several = self.accounts.list.len() > 1;
        for (n, line) in self.side().into_iter().enumerate().skip(self.folder_top).take(visible) {
            let y = r.y + 2 + (n - self.folder_top) as i32 * ROW;
            match line {
                Side::Account(i) => {
                    let bar = Rect::new(r.x + 2, y, r.w - 4, ROW);
                    self.canvas.fill(bar, FACE);
                    self.canvas.raised(bar);
                    let now = i == self.accounts.current;
                    let name = self.f.fit(&mail::clean(&self.accounts.list[i].email), r.w - 14);
                    self.f.text(&mut self.canvas, r.x + 7, y + 1, &name, DARK);
                    if now {
                        // Drawn twice, one pixel apart: bold.
                        self.f.text(&mut self.canvas, r.x + 8, y + 1, &name, DARK);
                    }
                }
                Side::Folder(i) => {
                    let folder = &self.folders[i];
                    let on = i == self.folder;
                    if on {
                        self.canvas.fill(Rect::new(r.x + 2, y, r.w - 4, ROW), HILITE);
                    }
                    let name = match folder.role {
                        Role::Inbox => tr("Kotak Masuk", "Inbox"),
                        Role::Drafts => tr("Konsep", "Drafts"),
                        Role::Sent => tr("Terkirim", "Sent"),
                        Role::Junk => "Spam",
                        Role::Trash => tr("Sampah", "Trash"),
                        Role::Other => &folder.name,
                    };
                    let indent = if several { 8 } else { 0 };
                    self.canvas.art(r.x + 6 + indent, y + 3, &ruztpi_icons::FOLDER, ruztpi_icons::color);
                    let name = self.f.fit(name, r.w - 32 - indent);
                    self.f.text(&mut self.canvas, r.x + 26 + indent, y + 1, &name, if on { LIGHT } else { DARK });
                }
            }
        }
        self.draw_list();
        self.draw_letter();
    }

    fn draw_list(&mut self) {
        let r = self.list_rect();
        self.canvas.field(r, LIGHT);
        let scroll = self.list_scroll();
        let right = scroll.rect.x;
        let sent = self.current().is_some_and(|f| matches!(f.role, Role::Sent | Role::Drafts));
        let width = right - r.x - 2;
        let who = (width * 28 / 100).clamp(90, 220);
        let x = [r.x + 2, r.x + 2 + who, right - 126, right];
        let heads = [if sent { tr("Kepada", "To") } else { tr("Dari", "From") }, tr("Subjek", "Subject"), tr("Tanggal", "Date")];
        for (i, head) in heads.into_iter().enumerate() {
            let q = Rect::new(x[i], r.y + 2, x[i + 1] - x[i], HEAD);
            self.canvas.fill(q, FACE);
            self.canvas.raised(q);
            self.f.text(&mut self.canvas, q.x + 5, q.y + 2, head, DARK);
        }
        let visible = self.list_visible();
        for (n, row) in self.rows.iter().enumerate().skip(self.list_top).take(visible) {
            let y = r.y + 2 + HEAD + (n - self.list_top) as i32 * ROW;
            let on = self.selected == Some(n);
            if on {
                self.canvas.fill(Rect::new(x[0], y, right - x[0], ROW), HILITE);
            }
            let ink = if on { LIGHT } else { DARK };
            let person = if sent { &row.to } else { &row.from };
            let mark = if row.answered { "\u{21a9} " } else { "" };
            let texts = [person.clone(), format!("{mark}{}", row.subject), row.date.clone()];
            for (i, text) in texts.into_iter().enumerate() {
                // Unread messages have a dot and are drawn twice, one pixel apart: bold.
                let indent = if i == 0 { 14 } else { 5 };
                let text = self.f.fit(&text, x[i + 1] - x[i] - indent - 4);
                self.f.text(&mut self.canvas, x[i] + indent, y + 1, &text, ink);
                if !row.seen {
                    self.f.text(&mut self.canvas, x[i] + indent + 1, y + 1, &text, ink);
                }
            }
            if !row.seen {
                self.canvas.fill(Rect::new(x[0] + 4, y + 6, 6, 6), if on { LIGHT } else { HILITE });
            }
        }
        if self.rows.is_empty() && self.pending == 0 && self.connected {
            self.label(r.x + 12, r.y + HEAD + 10, tr("Tidak ada pesan.", "No messages."), SHADOW);
        }
        scroll.draw(&mut self.canvas, None);
    }

    fn draw_letter(&mut self) {
        let h = self.header_rect();
        self.canvas.sunken(h);
        let attachments = self.attachment_rects();
        if let Some((_, l)) = &self.letter {
            let people = |list: &[(String, String)]| list.iter().map(mail::shown).collect::<Vec<_>>().join(", ");
            let subject = format!("{}   ({})", l.subject, l.date);
            let mut to = people(&l.to);
            if !l.cc.is_empty() {
                to = format!("{to}   Cc: {}", people(&l.cc));
            }
            let lines = [(tr("Dari:", "From:"), people(&l.from)), (tr("Kepada:", "To:"), to), (tr("Subjek:", "Subject:"), subject)];
            let total = l.attachments.len();
            for (i, (label, text)) in lines.into_iter().enumerate() {
                let y = h.y + 4 + i as i32 * 17;
                self.f.text(&mut self.canvas, h.x + 6, y, label, SHADOW);
                let text = self.f.fit(&text, h.w - 78);
                self.f.text(&mut self.canvas, h.x + 70, y, &text, DARK);
            }
            if total > 0 {
                let y = h.y + 3 * 17 + 6;
                self.label(h.x + 6, y + 3, tr("Lampiran:", "Files:"), SHADOW);
                let mut end = h.x + 70;
                for (r, name) in &attachments {
                    let name = self.f.fit(name, r.w - 10);
                    button(&mut self.canvas, &mut self.f, *r, &name, false);
                    end = r.x + r.w + 4;
                }
                if total > attachments.len() {
                    self.label(end, y + 3, &format!("+{}", total - attachments.len()), DARK);
                }
            }
        }
        if self.pictures_offered() {
            let b = self.pictures_button();
            self.label(h.x + 6, b.y + 3, tr("Gambar dari internet tidak dimuat.", "Pictures from the internet are not loaded."), SHADOW);
            let text = tr("Tampilkan gambar", "Show pictures");
            button(&mut self.canvas, &mut self.f, b, text, false);
        }
        if self.html_shown() {
            return self.draw_page();
        }
        let empty = match (&self.letter, self.selected) {
            (Some((_, l)), _) if l.text.is_empty() => tr("(Pesan ini tidak berisi teks.)", "(This message has no text.)"),
            (Some(_), _) => "",
            (None, Some(_)) => tr("Membuka pesan...", "Opening..."),
            (None, None) => tr("Pilih pesan untuk membacanya.", "Choose a message to read it."),
        };
        self.draw_text(false);
        let r = self.text_inner();
        self.label(r.x, r.y, empty, SHADOW);
    }

    fn draw_page(&mut self) {
        let r = self.text_rect();
        self.canvas.field(r, LIGHT);
        let scroll = self.text_scroll();
        let view = self.page_view();
        let (Some(web), Some(fonts)) = (&self.web, &mut self.page_fonts) else { return };
        let (w, h) = (self.canvas.w, self.canvas.h);
        let mut fb = Fb::from_px(w, h, std::mem::take(&mut self.canvas.px));
        web.view.draw(&mut fb, fonts, view.x, view.y, view.w, view.h, web.scroll);
        self.canvas.px = fb.into_px();
        scroll.draw(&mut self.canvas, None);
    }

    fn draw_text(&mut self, caret: bool) {
        let r = self.text_rect();
        self.canvas.field(r, LIGHT);
        let inner = self.text_inner();
        let scroll = self.text_scroll();
        let show = self.screen == Screen::Compose || self.letter.is_some();
        let (e, f) = match (&mut self.compose, self.screen) {
            (Some(c), Screen::Compose) => (&mut c.body, &mut self.f),
            _ => (&mut self.body, &mut self.f),
        };
        if show {
            e.draw(&mut self.canvas, f, inner, caret);
        }
        scroll.draw(&mut self.canvas, None);
    }

    fn draw_compose(&mut self) {
        let labels = [
            tr("Kepada:", "To:"),
            tr("Tembusan:", "Cc:"),
            tr("Cc buta:", "Bcc:"),
            tr("Subjek:", "Subject:"),
        ];
        for (i, label) in labels.into_iter().enumerate() {
            let r = self.compose_field(i);
            self.label(8, r.y + 3, label, DARK);
            if let Some(c) = &self.compose {
                draw_field(&mut self.canvas, &mut self.f, r, &c.fields[i], c.focus == i, false);
            }
        }
        let attachments = self.attachment_rects();
        let w = self.work();
        let y = w.y + 6 + 4 * 25;
        self.label(8, y + 3, tr("Lampiran:", "Files:"), DARK);
        for (r, name) in &attachments {
            let name = self.f.fit(name, r.w - 10);
            button(&mut self.canvas, &mut self.f, *r, &name, false);
        }
        let total = self.compose.as_ref().map_or(0, |c| c.attachments.len());
        if total == 0 {
            self.label(90, y + 3, tr("(tidak ada)", "(none)"), SHADOW);
        } else if total > attachments.len() {
            let end = attachments.last().map_or(90, |a| a.0.x + a.0.w + 4);
            self.label(end, y + 3, &format!("+{}", total - attachments.len()), DARK);
        }
        let caret = self.compose.as_ref().is_some_and(|c| c.focus == 4);
        self.draw_text(caret);
    }

    fn draw_modal(&mut self) {
        let Some(r) = self.modal_rect() else { return };
        let frame = Rect::new(r.x - 3, r.y - 22, r.w + 6, r.h + 25);
        self.canvas.fill(frame, FACE);
        self.canvas.raised(frame);
        self.canvas.fill(Rect::new(r.x, r.y - 19, r.w, 18), HILITE);
        let title = match &mut self.modal {
            Some(Modal::Message(m, _)) => m.title().to_string(),
            Some(Modal::File(d, _)) => d.title().to_string(),
            None => return,
        };
        self.f.text(&mut self.canvas, r.x + 5, r.y - 17, &title, LIGHT);
        match &mut self.modal {
            Some(Modal::Message(m, _)) => self.canvas.blit(r, m.render()),
            Some(Modal::File(d, _)) => self.canvas.blit(r, d.render()),
            None => {}
        }
    }
}

/// Which commands are enabled now, taken so that the menus can be asked while drawing.
struct Enabled(u32, bool);

impl State<C> for Enabled {
    fn enabled(&self, command: C) -> bool {
        self.0 & 1 << command as u32 != 0
    }

    fn checked(&self, command: C) -> bool {
        command == C::Plain && self.1
    }

    fn toolbar(&self) -> bool {
        true
    }

    fn status_bar(&self) -> bool {
        true
    }
}

const ALL: [C; 19] = [
    C::Account, C::SaveAttachment, C::Quit, C::Get, C::New, C::Reply, C::ReplyAll, C::Forward,
    C::Delete, C::Unread, C::Older, C::Send, C::Attach, C::Discard, C::About, C::Plain, C::Pictures, C::AddAccount, C::RemoveAccount,
];

fn set_field(field: &mut TextField, text: String) {
    field.set(text);
    field.move_to(field.text().len(), false);
}

/// A long address cut into lines that fit a message box, without its end if it is very long.
fn broken(address: &str) -> String {
    let chars: Vec<char> = mail::clean(address).chars().collect();
    let mut lines: Vec<String> = chars.chunks(36).take(5).map(|c| c.iter().collect()).collect();
    if chars.len() > 36 * 5 {
        lines.push("...".into());
    }
    lines.join("\n")
}

fn home() -> PathBuf {
    std::env::var_os("HOME").map_or_else(|| "/".into(), PathBuf::from)
}

fn size(bytes: usize) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1 << 20 {
        format!("{} KB", bytes >> 10)
    } else {
        format!("{:.1} MB", bytes as f64 / f64::from(1 << 20))
    }
}

fn kind_of(name: &str) -> &'static str {
    let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "txt" | "md" | "log" => "text/plain",
        "pdf" => "application/pdf",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "zip" => "application/zip",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        _ => "application/octet-stream",
    }
}

/// The part of a field that is visible: it ends so that the cursor is inside.
fn window_of(f: &mut Fonts, text: &str, cursor: usize, max: i32) -> (usize, usize) {
    let mut start = 0;
    while start < cursor && f.width(&text[start..cursor]) > max {
        start += text[start..].chars().next().map_or(1, char::len_utf8);
    }
    let mut end = start;
    let mut used = 0;
    for c in text[start..].chars() {
        used += f.width(c.encode_utf8(&mut [0; 4]));
        if used > max {
            break;
        }
        end += c.len_utf8();
    }
    (start, end)
}

/// What a field shows, with the cursor and selection as positions in it. A password is dots.
fn view(field: &TextField, mask: bool) -> (String, usize, (usize, usize)) {
    if !mask {
        return (field.text().to_string(), field.cursor(), field.selection());
    }
    let dot = '\u{2022}';
    let at = |i: usize| field.text()[..i].chars().count() * dot.len_utf8();
    let (a, b) = field.selection();
    (field.text().chars().map(|_| dot).collect(), at(field.cursor()), (at(a), at(b)))
}

fn draw_field(c: &mut Canvas, f: &mut Fonts, r: Rect, field: &TextField, focus: bool, mask: bool) {
    c.field(r, LIGHT);
    let (text, cursor, (a, b)) = view(field, mask);
    let (start, end) = window_of(f, &text, if focus { cursor } else { 0 }, r.w - 12);
    let (x, y) = (r.x + 5, r.y + 3);
    f.text(c, x, y, &text[start..end], DARK);
    if focus {
        let (s, e) = (a.clamp(start, end), b.clamp(start, end));
        if s < e {
            let sx = x + f.width(&text[start..s]);
            c.fill(Rect::new(sx, y, f.width(&text[s..e]), 15), HILITE);
            f.text(c, sx, y, &text[s..e], LIGHT);
        }
        let cx = x + f.width(&text[start..cursor.clamp(start, end)]);
        c.fill(Rect::new(cx, y, 1, 14), DARK);
    }
}

/// The byte position in a field that was clicked.
fn index_at(f: &mut Fonts, field: &TextField, r: Rect, x: i32, mask: bool) -> usize {
    let (text, cursor, _) = view(field, mask);
    let (start, end) = window_of(f, &text, cursor, r.w - 12);
    let mut used = r.x + 5;
    let mut chars = text[..start].chars().count();
    for c in text[start..end].chars() {
        let w = f.width(c.encode_utf8(&mut [0; 4]));
        if x < used + w / 2 {
            break;
        }
        used += w;
        chars += 1;
    }
    field.text().char_indices().nth(chars).map_or(field.text().len(), |p| p.0)
}
