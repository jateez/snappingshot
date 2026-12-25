//! Image analysis that needs no UI: finding emails and phone numbers in recognized text,
//! trimming plain borders ("perfect screenshot"), reading QR codes and picking colours.
//!
//! Everything works on BGRA pixels in image coordinates and is unit-tested.

use crate::geometry::{PixelRect, Rect};

/// One word from the OCR engine, in image pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct OcrWord {
    pub text: String,
    pub rect: Rect,
}

/// Recognized lines as plain text (words joined by spaces, lines by newlines).
pub fn lines_to_text(lines: &[Vec<OcrWord>]) -> String {
    lines
        .iter()
        .map(|l| l.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" "))
        .collect::<Vec<_>>()
        .join("\n")
}

fn union(a: Rect, b: Rect) -> Rect {
    Rect::new(a.x0.min(b.x0), a.y0.min(b.y0), a.x1.max(b.x1), a.y1.max(b.y1))
}

fn is_email(s: &str) -> bool {
    let s = s.trim_matches(|c: char| !c.is_alphanumeric());
    let Some((user, domain)) = s.split_once('@') else { return false };
    let ok = |c: char| c.is_alphanumeric() || "._%+-".contains(c);
    !user.is_empty()
        && user.chars().all(ok)
        && domain.chars().all(|c| c.is_alphanumeric() || ".-".contains(c))
        && domain.split('.').filter(|p| !p.is_empty()).count() >= 2
        && domain.rsplit('.').next().is_some_and(|tld| tld.len() >= 2)
}

fn is_phone_part(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_digit() || "+()-./".contains(c))
}

fn digits(s: &str) -> usize {
    s.chars().filter(char::is_ascii_digit).count()
}

/// `2024-05-01`, `01/05/2024`, `1.5.2024`: digit groups shaped like a date.
fn looks_like_date(s: &str) -> bool {
    let groups: Vec<usize> =
        s.split(|c: char| !c.is_ascii_digit()).filter(|g| !g.is_empty()).map(str::len).collect();
    let short = |n: usize| (1..=2).contains(&n);
    matches!(groups.as_slice(), [4, m, d] if short(*m) && short(*d))
        || matches!(groups.as_slice(), [d, m, 4] if short(*d) && short(*m))
}

/// IPv4 addresses (`192.168.100.1`) and 4-part dotted version strings (`10.0.19045.1234`).
fn looks_like_dotted_id(s: &str) -> bool {
    let parts: Vec<&str> = s.split('.').collect();
    parts.len() >= 4 && parts.iter().all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
}

/// Areas covering email addresses and phone numbers, padded slightly.
pub fn find_sensitive(lines: &[Vec<OcrWord>], pad: f32) -> Vec<Rect> {
    let mut out = Vec::new();
    for line in lines {
        // Emails: one word, or "name @ domain" split into three by the OCR engine.
        let mut i = 0;
        while i < line.len() {
            if is_email(&line[i].text) {
                out.push(line[i].rect);
            } else if i + 2 < line.len()
                && line[i + 1].text == "@"
                && is_email(&format!("{}@{}", line[i].text, line[i + 2].text))
            {
                out.push(union(line[i].rect, line[i + 2].rect));
                i += 2;
            }
            i += 1;
        }
        // Phone numbers: runs of digit-ish words with 7–15 digits in total.
        let mut i = 0;
        while i < line.len() {
            if !is_phone_part(&line[i].text) || digits(&line[i].text) == 0 {
                i += 1;
                continue;
            }
            let mut j = i;
            let mut n = 0;
            while j < line.len() && is_phone_part(&line[j].text) && n + digits(&line[j].text) <= 15
            {
                n += digits(&line[j].text);
                j += 1;
            }
            // Drop trailing separators-only words.
            while j > i + 1 && digits(&line[j - 1].text) == 0 {
                j -= 1;
            }
            let joined: String = line[i..j].iter().map(|w| w.text.as_str()).collect();
            if (7..=15).contains(&n) && !looks_like_date(&joined) && !looks_like_dotted_id(&joined)
            {
                out.push(line[i + 1..j].iter().fold(line[i].rect, |r, w| union(r, w.rect)));
            }
            i = j.max(i + 1);
        }
    }
    out.into_iter().map(|r| r.inflate(pad)).collect()
}

/// Shrinks `rect` past rows and columns that are a single flat colour (within a small
/// tolerance), the way a hand-tuned crop would. Returns `rect` unchanged if nothing is left.
pub fn trim_borders(bgra: &[u8], width: u32, rect: PixelRect) -> PixelRect {
    const TOLERANCE: i32 = 24;
    let px = |x: u32, y: u32| {
        let i = ((y * width + x) * 4) as usize;
        [bgra[i] as i32, bgra[i + 1] as i32, bgra[i + 2] as i32]
    };
    let same =
        |a: [i32; 3], b: [i32; 3]| (0..3).map(|c| (a[c] - b[c]).abs()).sum::<i32>() <= TOLERANCE;
    let (mut x0, mut y0) = (rect.x, rect.y);
    let (mut x1, mut y1) = (rect.x + rect.width, rect.y + rect.height); // exclusive
    let row_flat = |y: u32, x0: u32, x1: u32, c: [i32; 3]| (x0..x1).all(|x| same(px(x, y), c));
    let col_flat = |x: u32, y0: u32, y1: u32, c: [i32; 3]| (y0..y1).all(|y| same(px(x, y), c));
    if rect.width == 0 || rect.height == 0 {
        return rect;
    }
    let bg = px(x0, y0);
    while y0 + 1 < y1 && row_flat(y0, x0, x1, bg) {
        y0 += 1;
    }
    while y1 - 1 > y0 && row_flat(y1 - 1, x0, x1, bg) {
        y1 -= 1;
    }
    while x0 + 1 < x1 && col_flat(x0, y0, y1, bg) {
        x0 += 1;
    }
    while x1 - 1 > x0 && col_flat(x1 - 1, y0, y1, bg) {
        x1 -= 1;
    }
    let trimmed = PixelRect { x: x0, y: y0, width: x1 - x0, height: y1 - y0 };
    if trimmed.width < 4 || trimmed.height < 4 { rect } else { trimmed }
}

/// Decodes every QR code inside `rect`.
pub fn decode_qr(bgra: &[u8], width: u32, rect: PixelRect) -> Vec<String> {
    if rect.width < 21 || rect.height < 21 {
        return Vec::new();
    }
    let mut img = rqrr::PreparedImage::prepare_from_greyscale(
        rect.width as usize,
        rect.height as usize,
        |x, y| {
            let i = (((rect.y + y as u32) * width + rect.x + x as u32) * 4) as usize;
            // Rec. 601 luma from BGRA.
            ((bgra[i] as u32 * 29 + bgra[i + 1] as u32 * 150 + bgra[i + 2] as u32 * 77) >> 8) as u8
        },
    );
    img.detect_grids().into_iter().filter_map(|g| g.decode().ok().map(|(_, s)| s)).collect()
}

/// Whether a decoded string is something the shell can open (web link, mail, phone…).
pub fn is_openable(s: &str) -> bool {
    let lower = s.trim().to_ascii_lowercase();
    ["http://", "https://", "mailto:", "tel:", "sms:"].iter().any(|p| lower.starts_with(p))
}

/// `0xRRGGBB` of the pixel at (`x`, `y`).
pub fn pixel_rgb(bgra: &[u8], width: u32, x: u32, y: u32) -> u32 {
    let i = ((y * width + x) * 4) as usize;
    (bgra[i + 2] as u32) << 16 | (bgra[i + 1] as u32) << 8 | bgra[i] as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(text: &str, x: f32) -> OcrWord {
        OcrWord { text: text.into(), rect: Rect::new(x, 0.0, x + 10.0, 10.0) }
    }

    #[test]
    fn finds_emails_and_phone_numbers() {
        let line = vec![
            word("Mail", 0.0),
            word("jane.doe@example.com,", 20.0),
            word("call", 40.0),
            word("+1", 60.0),
            word("(555)", 80.0),
            word("123-4567", 100.0),
            word("or", 120.0),
            word("2024", 140.0),
        ];
        let found = find_sensitive(&[line], 0.0);
        assert_eq!(
            found,
            vec![Rect::new(20.0, 0.0, 30.0, 10.0), Rect::new(60.0, 0.0, 110.0, 10.0)]
        );
    }

    #[test]
    fn ignores_years_versions_and_split_at_handles() {
        let line = vec![
            word("v1.2.3", 0.0),
            word("2024-05-01", 20.0),
            word("192.168.100.1", 40.0),
            word("@user", 60.0),
        ];
        assert!(find_sensitive(&[line], 0.0).is_empty());
        let split = vec![word("bob", 0.0), word("@", 20.0), word("mail.org", 40.0)];
        assert_eq!(find_sensitive(&[split], 0.0), vec![Rect::new(0.0, 0.0, 50.0, 10.0)]);
    }

    #[test]
    fn joins_lines_as_text() {
        let lines = vec![vec![word("a", 0.0), word("b", 0.0)], vec![word("c", 0.0)]];
        assert_eq!(lines_to_text(&lines), "a b\nc");
    }

    #[test]
    fn trims_flat_borders() {
        let (w, h) = (20u32, 20u32);
        let mut px = [255u8, 255, 255, 255].repeat((w * h) as usize);
        for y in 5..12 {
            for x in 6..15 {
                let i = ((y * w + x) * 4) as usize;
                px[i..i + 3].copy_from_slice(&[0, 0, 0]);
            }
        }
        let r = trim_borders(&px, w, PixelRect { x: 0, y: 0, width: w, height: h });
        assert_eq!(r, PixelRect { x: 6, y: 5, width: 9, height: 7 });
        // A flat image stays as it was.
        let flat = [7u8, 7, 7, 255].repeat((w * h) as usize);
        let whole = PixelRect { x: 0, y: 0, width: w, height: h };
        assert_eq!(trim_borders(&flat, w, whole), whole);
    }

    #[test]
    fn openable_links() {
        assert!(is_openable("https://example.com"));
        assert!(is_openable("MAILTO:a@b.c"));
        assert!(!is_openable("javascript:alert(1)"));
        assert!(!is_openable("hello"));
    }

    #[test]
    fn picks_pixel_colour() {
        let px = [0x33u8, 0x22, 0x11, 255];
        assert_eq!(pixel_rgb(&px, 1, 0, 0), 0x112233);
    }
}
