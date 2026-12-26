//! The HTML body of a message, laid out by ruztpi-html. Scripts are ignored and nothing is
//! fetched unless the reader asks for the pictures.

use crate::mail::Letter;
use ruztpi_html::{Options, View};

const FONT_SIZE: u16 = 14;
/// Pictures from the internet that are fetched for one message.
const MAX_PICTURES: usize = 40;
/// All of them together.
pub const MAX_DOWNLOAD: usize = 8 << 20;

pub struct Web {
    pub view: Box<View>,
    /// First line of the page that is shown, in pixels.
    pub scroll: i32,
    /// Pictures on the internet that were not asked for yet: their number and address.
    pub remote: Vec<(usize, String)>,
}

impl Web {
    pub fn new(view: Box<View>) -> Self {
        let remote = view
            .images()
            .iter()
            .enumerate()
            .filter(|(_, i)| matches!(i.url.scheme(), "http" | "https"))
            // A picture of a dot or two only tells the sender that the message was opened.
            .filter(|(_, i)| !(i.w.is_some_and(|w| w <= 2) && i.h.is_some_and(|h| h <= 2)))
            .map(|(n, i)| (n, i.url.to_string()))
            .take(MAX_PICTURES)
            .collect();
        Web { view, scroll: 0, remote }
    }
}

/// `%40` and the like in an address.
pub fn unescape(s: &str) -> String {
    let query = format!("x={}", s.replace('+', "%2B").replace('&', "%26"));
    url::form_urlencoded::parse(query.as_bytes()).next().map(|p| p.1.into_owned()).unwrap_or_default()
}

/// Parses the HTML of a message and fills in the pictures that came with it. This can take a
/// while, so it is done by the thread that fetched the message.
pub fn prepare(letter: &Letter, width: i32) -> Option<Box<View>> {
    let html = letter.html.as_deref()?;
    let mut view = View::new(html, &Options { width, font_size: FONT_SIZE, css: true });
    let names: Vec<(usize, String)> = view
        .images()
        .iter()
        .enumerate()
        .filter(|(_, i)| i.url.scheme() == "cid")
        .map(|(n, i)| (n, unescape(i.url.path())))
        .collect();
    for (n, name) in names {
        if let Some((_, data)) = letter.inline.iter().find(|p| p.0 == name) {
            // One that cannot be decoded keeps its alternative text.
            let _ = view.set_image(n, data);
        }
    }
    Some(Box::new(view))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ruztpi_html::{Fb, Fonts};

    #[test]
    fn embedded_styles_and_pictures() {
        let raw = b"MIME-Version: 1.0\r\nContent-Type: multipart/related; boundary=b\r\n\r\n\
--b\r\nContent-Type: text/html\r\n\r\n<html><head><style>.k{background:#ff0000;color:#ffffff}.s{display:none}</style></head>\
<body style=\"background-color:#00ff00\"><p class=s>tersembunyi</p><p class=k>merah</p>\
<p style=\"color:#0000ff\">biru <a href='https://a.id/x'>tautan</a></p><script>x</script>\
<img src=\"cid:logo%40x\" alt=Logo width=8 height=8><img src=\"https://a.id/p.png\"><img src=\"https://a.id/t.gif\" width=1 height=1></body></html>\r\n\
--b\r\nContent-Type: image/gif\r\nContent-ID: <logo@x>\r\nContent-Transfer-Encoding: base64\r\n\r\n\
R0lGODlhAQABAIAAAP8AAAAAACH5BAAAAAAALAAAAAABAAEAAAICRAEAOw==\r\n--b--\r\n";
        let letter = crate::mail::read(raw);
        let mut web = Web::new(prepare(&letter, 400).unwrap());
        assert!(web.view.has_image(0));
        assert_eq!(web.remote, [(1, "https://a.id/p.png".to_string())]);
        let mut fonts = Fonts::new().unwrap();
        web.view.layout(&mut fonts, 400, 1.0);
        let text = web.view.text();
        assert!(text.contains("merah") && text.contains("biru tautan") && !text.contains("tersembunyi"), "{text}");
        let mut fb = Fb::new(400, 300);
        web.view.draw(&mut fb, &mut fonts, 0, 0, 400, 300, 0);
        let px = fb.into_px();
        assert!(px.contains(&0x00ff00) && px.contains(&0xff0000));
        // Letters are smoothed, so their blue is mixed a little with the green behind it.
        assert!(px.iter().any(|p| p & 255 > 200 && p >> 8 & 255 < 80 && p >> 16 == 0), "blue text");
    }
}
