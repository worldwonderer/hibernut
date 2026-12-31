//! Pictures inside a session: what the page may be given.

/// Bigger ones aren't shown.
pub const MAX_BYTES: usize = 10 << 20;

#[derive(Debug, PartialEq)]
pub enum Refused {
    TooLarge,
    /// Not a picture, or of a kind that isn't shown (SVG can carry scripts).
    Unsupported,
}

/// A picture's media type and bytes. The session's own word for its type isn't
/// taken: only the bytes count.
pub fn decode(base64: &str) -> Result<(&'static str, Vec<u8>), Refused> {
    if base64.len() / 4 * 3 > MAX_BYTES + 2 {
        return Err(Refused::TooLarge);
    }
    let bytes = from_base64(base64).ok_or(Refused::Unsupported)?;
    if bytes.len() > MAX_BYTES {
        return Err(Refused::TooLarge);
    }
    Ok((media_type(&bytes).ok_or(Refused::Unsupported)?, bytes))
}

fn media_type(b: &[u8]) -> Option<&'static str> {
    if b.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Some("image/png");
    }
    if b.starts_with(b"\xff\xd8\xff") {
        return Some("image/jpeg");
    }
    if b.starts_with(b"GIF87a") || b.starts_with(b"GIF89a") {
        return Some("image/gif");
    }
    if b.starts_with(b"RIFF") && b.get(8..12) == Some(b"WEBP") {
        return Some("image/webp");
    }
    // `ftyp`, then the brand, its version and the others it goes by.
    if b.get(4..8) == Some(b"ftyp") {
        let end = u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize;
        let mut brands = b[8..end.clamp(8, b.len())].as_chunks::<4>().0.iter().enumerate();
        if brands.any(|(i, brand)| i != 1 && (brand == b"avif" || brand == b"avis")) {
            return Some("image/avif");
        }
    }
    None
}

fn from_base64(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len() / 4 * 3 + 3);
    let (mut acc, mut bits) = (0u32, 0);
    for c in s.trim_end().trim_end_matches('=').bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'\r' | b'\n' => continue,
            _ => return None,
        };
        acc = acc << 6 | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64() {
        for (text, bytes) in [("", &b""[..]), ("Zg==", b"f"), ("Zm8=", b"fo"), ("Zm9v", b"foo"), ("Zm9v\r\nYmFy", b"foobar"), ("+/+/", b"\xfb\xff\xbf")] {
            assert_eq!(from_base64(text).as_deref(), Some(bytes), "{text}");
        }
        assert_eq!(from_base64("Zm9v YmFy!"), None);
    }

    #[test]
    fn only_the_bytes_decide() {
        assert_eq!(media_type(b"\x89PNG\r\n\x1a\nrest"), Some("image/png"));
        assert_eq!(media_type(b"\xff\xd8\xff\xe0"), Some("image/jpeg"));
        assert_eq!(media_type(b"GIF89a.."), Some("image/gif"));
        assert_eq!(media_type(b"RIFF\x10\0\0\0WEBPVP8 "), Some("image/webp"));
        assert_eq!(media_type(b"\0\0\0\x1cftypmif1\0\0\0\0mif1avifmiaf"), Some("image/avif"));
        assert_eq!(media_type(b"\0\0\0\x18ftypheic\0\0\0\0mif1heic"), None);
        // The brand's version isn't a brand, and what comes after the box isn't either.
        assert_eq!(media_type(b"\0\0\0\x10ftypheicavifavif"), None);
        for other in [&b"<svg xmlns='http://www.w3.org/2000/svg'/>"[..], b"<?xml version='1.0'?><svg/>", b"<html>", b"", b"\0\0\0\0ftyp", b"\xff\xff\xff\xffftypisom"] {
            assert_eq!(media_type(other), None);
        }
    }

    #[test]
    fn too_large() {
        let png = |len: usize| {
            let mut s = String::from("iVBORw0KGgoA");
            s.push_str(&"AAAA".repeat((len - 9) / 3));
            s
        };
        assert_eq!(decode(&png(9)).unwrap().0, "image/png");
        assert_eq!(decode(&png(MAX_BYTES + 5)), Err(Refused::TooLarge));
        assert_eq!(decode(&png(MAX_BYTES + 3000)), Err(Refused::TooLarge));
        assert_eq!(decode("PHN2Zz4="), Err(Refused::Unsupported));
    }
}
