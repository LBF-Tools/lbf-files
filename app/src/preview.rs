// SPDX-License-Identifier: MIT
//! The preview pane: text and code shown directly, installed preview handlers (PDF, Office, …) hosted like in
//! Explorer, and a large thumbnail for everything else (pictures, videos, folders).

use std::io::Read;
use std::path::Path;
use windows::core::GUID;

/// Text-like files shown as text (others may still be text: see [`looks_text`]).
const TEXT_EXTS: &[&str] = &[
    "txt",
    "md",
    "log",
    "ini",
    "cfg",
    "conf",
    "toml",
    "yaml",
    "yml",
    "json",
    "xml",
    "csv",
    "tsv",
    "rs",
    "c",
    "h",
    "cpp",
    "hpp",
    "cs",
    "java",
    "kt",
    "go",
    "py",
    "rb",
    "js",
    "ts",
    "tsx",
    "jsx",
    "css",
    "scss",
    "html",
    "htm",
    "sql",
    "sh",
    "ps1",
    "bat",
    "cmd",
    "reg",
    "gitignore",
    "editorconfig",
    "srt",
    "ftl",
    "lock",
];
const MAX_TEXT: usize = 256 * 1024;

pub enum Kind {
    Text,
    /// The contents of a ZIP, 7z, TAR, CAB… file.
    Archive,
    Handler(GUID),
    Thumbnail,
}

fn ext(p: &Path) -> String {
    p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
}

/// No NUL bytes in the first 4 KB (UTF-16 text has its BOM and is decoded separately).
fn looks_text(p: &Path) -> bool {
    let mut b = [0u8; 4096];
    let Ok(n) = std::fs::File::open(p).and_then(|mut f| f.read(&mut b)) else { return false };
    let b = &b[..n];
    b.starts_with(&[0xFF, 0xFE]) || b.starts_with(&[0xFE, 0xFF]) || (!b.is_empty() && !b.contains(&0))
}

/// How to show a disk item (folders and virtual items always get a thumbnail).
pub fn kind(path: Option<&Path>, dir: bool) -> Kind {
    let Some(p) = path.filter(|_| !dir) else { return Kind::Thumbnail };
    if crate::tools::in_cloud(p) {
        return Kind::Thumbnail;
    }
    let e = ext(p);
    // Archives list their contents (the shell's zip preview shows only a thumbnail).
    if lbf_archive::detect(p).is_some() && !matches!(e.as_str(), "docx" | "xlsx" | "pptx" | "odt" | "epub" | "jar" | "apk") {
        return Kind::Archive;
    }
    if TEXT_EXTS.contains(&e.as_str()) {
        return Kind::Text;
    }
    if let Some(clsid) = lbf_shell::preview::handler_for(p) {
        return Kind::Handler(clsid);
    }
    let size = std::fs::metadata(p).map(|m| m.len()).unwrap_or(u64::MAX);
    if size <= 4 * MAX_TEXT as u64 && looks_text(p) { Kind::Text } else { Kind::Thumbnail }
}

/// The start of a text file, decoded (UTF-8/16, legacy code pages), with CRLF line ends for the edit control.
pub fn text(p: &Path) -> Option<String> {
    let mut b = Vec::new();
    std::fs::File::open(p).ok()?.take(MAX_TEXT as u64).read_to_end(&mut b).ok()?;
    let (s, _) = lbf_text::encoding::decode(&b);
    Some(s.replace("\r\n", "\n").replace('\n', "\r\n"))
}

/// An archive's contents as text: one line per entry, folders last-slashed, sizes on the right.
pub fn archive_listing(p: &Path) -> Option<String> {
    let entries = lbf_archive::list(p, None).ok()?;
    let total: u64 = entries.iter().map(|e| e.size).sum();
    let mut out = format!("{} · {}\r\n\r\n", entries.len(), lbf_i18n::format_size(total));
    for e in entries.iter().take(2000) {
        let name = if e.is_dir { format!("{}/", e.name.trim_end_matches('/')) } else { e.name.clone() };
        let size = if e.is_dir { String::new() } else { lbf_i18n::format_size(e.size) };
        out.push_str(&format!("{name}   {size}{}\r\n", if e.encrypted { "  🔒" } else { "" }));
    }
    if entries.len() > 2000 {
        out.push_str(&format!("… +{}\r\n", entries.len() - 2000));
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decides_by_content() {
        let d = std::env::temp_dir().join(format!("lbffiles-prev-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("a.rs"), "fn main() {}\n").unwrap();
        std::fs::write(d.join("noext"), "plain words\nسلام\n").unwrap();
        std::fs::write(d.join("blob.bin"), [0u8, 1, 2, 3, 0, 9]).unwrap();
        assert!(matches!(kind(Some(&d.join("a.rs")), false), Kind::Text));
        assert!(matches!(kind(Some(&d.join("noext")), false), Kind::Text));
        assert!(matches!(kind(Some(&d.join("blob.bin")), false), Kind::Thumbnail));
        assert!(matches!(kind(Some(&d), true), Kind::Thumbnail));
        assert_eq!(text(&d.join("noext")).unwrap(), "plain words\r\nسلام\r\n");
        let _ = std::fs::remove_dir_all(&d);
    }
}
