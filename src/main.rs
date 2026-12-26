//! rmail: a small mail client (IMAP and SMTP) for the Raspberry Pi 1.

mod account;
mod app;
mod editor;
mod icons;
mod imap;
mod mail;
mod net;
mod remote;
mod smtp;
mod web;
mod worker;
mod x;

const ICON_16: &[u8; 1024] = include_bytes!("../assets/icon-16.argb");
const ICON_32: &[u8; 4096] = include_bytes!("../assets/icon-32.argb");

/// The window icon for `_NET_WM_ICON`: width, height and ARGB pixels, twice.
static ICON: [u32; 2 + 256 + 2 + 1024] = {
    let mut out = [0; 2 + 256 + 2 + 1024];
    macro_rules! put {
        ($at:expr, $side:expr, $data:expr) => {{
            let (at, side, data): (usize, u32, &[u8]) = ($at, $side, $data);
            out[at] = side;
            out[at + 1] = side;
            let mut i = 0;
            while i < data.len() / 4 {
                out[at + 2 + i] = u32::from_le_bytes([data[4 * i], data[4 * i + 1], data[4 * i + 2], data[4 * i + 3]]);
                i += 1;
            }
        }};
    }
    put!(0, 16, ICON_16);
    put!(258, 32, ICON_32);
    out
};

const HELP: &str = "\
rmail - Ruztpi Mail: email (IMAP dan SMTP) / mail client

Usage: rmail
       rmail --help | --version";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        None => {
            if let Err(e) = app::App::new().and_then(|mut a| a.run()) {
                eprintln!("rmail: {e}");
                std::process::exit(1);
            }
        }
        Some("--help" | "-h") => println!("{HELP}"),
        Some("--version" | "-V") => println!("rmail {}", env!("CARGO_PKG_VERSION")),
        Some(_) => {
            eprintln!("rmail: unknown argument: {}\n\n{HELP}", args.join(" "));
            std::process::exit(2);
        }
    }
}
