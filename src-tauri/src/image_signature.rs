//! Route only familiar JPEG, PNG and WebP names by their bounded signature.
//! The chosen decoder still validates the full file and its accepted identity.
use std::{
    fs::File,
    io::{self, Read},
    path::Path,
};

pub(crate) fn jpeg_name(path: &Path) -> bool {
    path.extension().and_then(|v| v.to_str()).is_some_and(|v| {
        matches!(
            v.to_ascii_lowercase().as_str(),
            "jpg" | "jpeg" | "jpe" | "jfif"
        )
    })
}

pub(crate) fn candidate(ext: &str) -> bool {
    matches!(ext, "png" | "webp" | "jpg" | "jpeg" | "jpe" | "jfif")
}

fn choose<'a>(declared: &'a str, bytes: &[u8]) -> &'a str {
    if !candidate(declared) {
        return declared;
    }
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        "png"
    } else if bytes.starts_with(b"\xff\xd8\xff") {
        if matches!(declared, "png" | "webp") {
            "jpg"
        } else {
            declared
        }
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        "webp"
    } else {
        // Preserve normal per-file diagnostics for malformed sources.
        declared
    }
}

pub(crate) fn extension(path: &Path) -> io::Result<String> {
    let declared = path
        .extension()
        .and_then(|v| v.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if !candidate(&declared) || !path.is_absolute() {
        return Ok(declared);
    }
    let mut signature = [0; 12];
    match File::open(path)?.read_exact(&mut signature) {
        Ok(()) => Ok(choose(&declared, &signature).to_owned()),
        Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => Ok(declared),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn routing_is_limited_to_three_formats_and_complete_signatures() {
        assert_eq!(choose("jpg", b"\x89PNG\r\n\x1a\n"), "png");
        assert_eq!(choose("png", b"\xff\xd8\xff\xe0"), "jpg");
        assert_eq!(choose("png", b"RIFF1234WEBP"), "webp");
        assert_eq!(choose("jpeg", b"RIFF1234WAVE"), "jpeg");
        assert_eq!(choose("jfif", b"\xff\xd8\xff"), "jfif");
        assert_eq!(choose("gif", b"RIFF1234WEBP"), "gif");
        assert_eq!(choose("jpg", b"\x89PNG"), "jpg");
    }
}
