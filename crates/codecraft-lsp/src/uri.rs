//! Paths as `file:` addresses.

use std::path::{Path, PathBuf};

pub fn to_uri(path: &Path) -> String {
    let path = path.to_string_lossy().replace('\\', "/");
    // `//server/share` on Windows already has both slashes.
    let mut uri = String::from(match () {
        () if path.starts_with("//") => "file:",
        () if path.starts_with('/') => "file://",
        () => "file:///",
    });
    for (i, byte) in path.bytes().enumerate() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b'~' => uri.push(byte as char),
            b':' if i == 1 => uri.push(':'),
            _ => uri += &format!("%{byte:02X}"),
        }
    }
    uri
}

/// On Windows with a capital drive letter, as some servers make it a small one.
pub fn from_uri(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let mut bytes = Vec::with_capacity(rest.len());
    let mut from = rest.bytes();
    while let Some(byte) = from.next() {
        if byte == b'%' {
            let digits = [from.next()?, from.next()?];
            bytes.push(u8::from_str_radix(std::str::from_utf8(&digits).ok()?, 16).ok()?);
        } else {
            bytes.push(byte);
        }
    }
    let path = String::from_utf8(bytes).ok()?;
    if !cfg!(windows) {
        return Some(path.into());
    }
    let path = path.replace('/', "\\");
    match path.strip_prefix('\\').map(|p| (p, p.as_bytes())) {
        Some((p, [drive, b':', ..])) if drive.is_ascii_alphabetic() => Some(format!("{}{}", drive.to_ascii_uppercase() as char, &p[1..]).into()),
        Some(_) => Some(path.into()),
        None => Some(format!("\\\\{path}").into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn there_and_back() {
        let paths: &[&str] = if cfg!(windows) {
            &[r"C:\a b\é#%.ts", r"\\server\share\x.py"]
        } else {
            &["/a b/é#%.ts"]
        };
        for path in paths {
            assert_eq!(from_uri(&to_uri(Path::new(path))).as_deref(), Some(Path::new(path)));
        }
        if cfg!(windows) {
            assert_eq!(to_uri(Path::new(r"C:\a b")), "file:///C:/a%20b");
            assert_eq!(from_uri("file:///c%3A/x"), Some(r"C:\x".into()));
        }
        assert_eq!(from_uri("untitled:1"), None);
        assert_eq!(from_uri("file:///%zz"), None);
    }
}
