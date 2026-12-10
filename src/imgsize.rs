//! Minimal image dimension probing (header parsing only, no decode).
//!
//! Used to decide whether an image is wider than a text column and should
//! be scaled to fit in PDF output. Supports the raster formats typst can
//! embed; anything else returns `None` and keeps natural sizing.

/// Pixel dimensions (width, height), when the header yields them.
pub fn probe(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        png(bytes)
    } else if bytes.starts_with(b"GIF8") {
        gif(bytes)
    } else if bytes.starts_with(b"BM") {
        bmp(bytes)
    } else if bytes.len() > 3 && bytes[0] == 0xFF && bytes[1] == 0xD8 {
        jpeg(bytes)
    } else if bytes.len() > 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        webp(bytes)
    } else {
        None
    }
}

fn png(b: &[u8]) -> Option<(u32, u32)> {
    // IHDR must be the first chunk: length(4) + "IHDR"(4) + w(4) + h(4).
    if b.len() < 24 || &b[12..16] != b"IHDR" {
        return None;
    }
    let w = u32::from_be_bytes(b[16..20].try_into().ok()?);
    let h = u32::from_be_bytes(b[20..24].try_into().ok()?);
    Some((w, h))
}

fn gif(b: &[u8]) -> Option<(u32, u32)> {
    if b.len() < 10 {
        return None;
    }
    let w = u16::from_le_bytes([b[6], b[7]]) as u32;
    let h = u16::from_le_bytes([b[8], b[9]]) as u32;
    Some((w, h))
}

fn bmp(b: &[u8]) -> Option<(u32, u32)> {
    if b.len() < 26 {
        return None;
    }
    let w = u32::from_le_bytes(b[18..22].try_into().ok()?);
    let h = u32::from_le_bytes(b[22..26].try_into().ok()?);
    Some((w, h))
}

/// Format sniffing by magic bytes, restricted to what the typst engine can
/// embed (the media types `typst_supported` enforces downstream).
///
/// Legacy readers mislabel extracted payloads — Mac PICT chunks arrive
/// labelled PNG, GIF bytes surface under a PNG name — and the typst
/// compiler aborts the whole document on mismatched bytes. Trust the
/// bytes, never the claimed type.
pub fn typst_format(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(b"\xFF\xD8\xFF") {
        Some("image/jpeg")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if bytes.len() > 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else if bytes.starts_with(b"<svg") {
        Some("image/svg+xml")
    } else if bytes.starts_with(b"<?xml") && bytes.windows(5).any(|w| w == b"<svg") {
        // An XML prologue may precede the <svg> root; other XML payloads
        // are not pictures this engine can draw.
        Some("image/svg+xml")
    } else {
        None
    }
}

fn jpeg(b: &[u8]) -> Option<(u32, u32)> {
    // Walk segment markers to the first SOFn frame header.
    let mut i = 2usize;
    while i + 9 < b.len() {
        if b[i] != 0xFF {
            i += 1;
            continue;
        }
        let marker = b[i + 1];
        // Standalone markers without length.
        if marker == 0xD8 || (0xD0..=0xD9).contains(&marker) {
            i += 2;
            continue;
        }
        let len = u16::from_be_bytes([b[i + 2], b[i + 3]]) as usize;
        let is_sof = matches!(marker,
            0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF);
        if is_sof {
            if i + 9 <= b.len() {
                let h = u16::from_be_bytes([b[i + 5], b[i + 6]]) as u32;
                let w = u16::from_be_bytes([b[i + 7], b[i + 8]]) as u32;
                return Some((w, h));
            }
            return None;
        }
        i += 2 + len;
    }
    None
}

fn webp(b: &[u8]) -> Option<(u32, u32)> {
    match &b[12..16] {
        b"VP8X" => {
            // 24-bit (w-1, h-1), little-endian, at offset 24.
            if b.len() < 30 {
                return None;
            }
            let w = 1 + (u32::from_le_bytes([b[24], b[25], b[26], 0]) & 0xFFFFFF);
            let h = 1 + (u32::from_le_bytes([b[27], b[28], b[29], 0]) & 0xFFFFFF);
            Some((w, h))
        }
        b"VP8 " => {
            // Lossy: keyframe header starts at 20; dims at 26 (14-bit LE).
            if b.len() < 30 {
                return None;
            }
            let w = u16::from_le_bytes([b[26], b[27]]) & 0x3FFF;
            let h = u16::from_le_bytes([b[28], b[29]]) & 0x3FFF;
            Some((w as u32, h as u32))
        }
        b"VP8L" => {
            // Lossless: signature 0x2F at 20, 14-bit dims packed at 21.
            if b.len() < 26 || b[20] != 0x2F {
                return None;
            }
            let bits = u32::from_le_bytes([b[21], b[22], b[23], b[24]]);
            let w = (bits & 0x3FFF) + 1;
            let h = ((bits >> 14) & 0x3FFF) + 1;
            Some((w, h))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 3x2 PNG (IHDR only prefix is enough for the probe).
    fn tiny_png() -> Vec<u8> {
        let mut v = vec![0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1A, b'\n'];
        v.extend_from_slice(&[0, 0, 0, 13]); // IHDR length
        v.extend_from_slice(b"IHDR");
        v.extend_from_slice(&3u32.to_be_bytes());
        v.extend_from_slice(&2u32.to_be_bytes());
        v
    }

    #[test]
    fn probes_png_gif_bmp() {
        assert_eq!(probe(&tiny_png()), Some((3, 2)));
        let mut gif = Vec::from(&b"GIF89a"[..]);
        gif.extend_from_slice(&[0, 0, 0, 0]); // canvas 0x0
        let _ = gif;
        assert_eq!(probe(b"GIF89a\x10\x00\x20\x00"), Some((16, 32)));
        let mut bmp = Vec::from(&b"BM"[..]);
        bmp.extend(std::iter::repeat_n(0u8, 16));
        bmp.extend_from_slice(&64u32.to_le_bytes());
        bmp.extend_from_slice(&48u32.to_le_bytes());
        assert_eq!(probe(&bmp), Some((64, 48)));
    }

    #[test]
    fn unknown_returns_none() {
        assert_eq!(probe(b"not an image at all"), None);
    }
}
