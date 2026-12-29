//! The raster images served from data a sender or contact chose (mail images, attachments, contact
//! photos): sniffed from the bytes, never taken from a declared type, so nothing active (HTML, SVG,
//! script) is served as an image. `is_svg` finds SVG for the one place that serves it, sandboxed.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AllowedImage {
    Png,
    Jpeg,
    Gif,
    WebP,
    Avif,
}

impl AllowedImage {
    pub(crate) fn content_type(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
            Self::Gif => "image/gif",
            Self::WebP => "image/webp",
            Self::Avif => "image/avif",
        }
    }
}

/// PNG, JPEG, GIF, WebP or AVIF, by the bytes' signature.
pub(crate) fn detect_allowed_image(data: &[u8]) -> Option<AllowedImage> {
    match infer::get(data).map(|t| t.mime_type()) {
        Some("image/png") => Some(AllowedImage::Png),
        Some("image/jpeg") => Some(AllowedImage::Jpeg),
        Some("image/gif") => Some(AllowedImage::Gif),
        Some("image/webp") => Some(AllowedImage::WebP),
        Some("image/avif") => Some(AllowedImage::Avif),
        _ => None,
    }
}

/// An SVG document by its bytes: an optional BOM, then an XML prolog (declaration, comments, doctype,
/// processing instructions, whitespace), then an `<svg` root element. Not a raster image: it may hold script,
/// so it is served only where nothing in it runs (the image proxy's sandbox, `email/attachments.rs`).
pub(crate) fn is_svg(data: &[u8]) -> bool {
    let mut rest = data.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(data);
    loop {
        rest = rest.trim_ascii_start();
        let end = if rest.starts_with(b"<?") {
            b"?>".as_slice()
        } else if rest.starts_with(b"<!--") {
            b"-->"
        } else if rest.starts_with(b"<!") {
            // a doctype; one with an internal subset ends at `]>`
            match (
                rest.iter().position(|&b| b == b'['),
                rest.iter().position(|&b| b == b'>'),
            ) {
                (Some(open), Some(close)) if open < close => b"]>".as_slice(),
                _ => b">",
            }
        } else {
            return rest.starts_with(b"<svg")
                && rest
                    .get(4)
                    .is_some_and(|b| b.is_ascii_whitespace() || *b == b'>' || *b == b'/');
        };
        let Some(at) = rest.windows(end.len()).position(|w| w == end) else {
            return false;
        };
        rest = &rest[at + end.len()..];
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn svg_is_found_by_its_root_element() {
        for svg in [
            &b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>"[..],
            b"<svg>",
            b"\xEF\xBB\xBF  \r\n<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<svg id=\"Ebene_1\">",
            b"<?xml version=\"1.0\"?><!-- Generator: Adobe Illustrator --><!DOCTYPE svg PUBLIC \
              \"-//W3C//DTD SVG 1.1//EN\" \"http://www.w3.org/Graphics/SVG/1.1/DTD/svg11.dtd\"><svg\tx>",
            b"<!DOCTYPE svg [<!ENTITY a \"b\">]>\n<svg>",
        ] {
            assert!(is_svg(svg), "{}", String::from_utf8_lossy(svg));
        }
        for other in [
            &b""[..],
            b"<svgx>",
            b"<svg",
            b"<html><svg>",
            b"<!-- <svg> unterminated",
            b"<?xml version=\"1.0\"?><html xmlns=\"http://www.w3.org/1999/xhtml\"><svg>",
            PNG,
        ] {
            assert!(!is_svg(other), "{}", String::from_utf8_lossy(other));
        }
    }

    /// A 1×1 PNG.
    pub(crate) const PNG: &[u8] =
        b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01\0\0\0\x01\x08\x06\0\0\0\x1f\x15\xc4\x89";

    #[test]
    fn image_detection_sniffs_bytes_not_declared_type() {
        assert_eq!(detect_allowed_image(PNG), Some(AllowedImage::Png));

        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg"><script>alert(1)</script></svg>"#;
        assert_eq!(detect_allowed_image(svg), None);

        let html = b"<!doctype html><script>alert(1)</script>";
        assert_eq!(detect_allowed_image(html), None);
    }
}
