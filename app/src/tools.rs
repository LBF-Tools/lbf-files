// SPDX-License-Identifier: MIT
//! Inline tools on the shared crates: compress (ZIP/7z), extract, and file hashes.

use lbf_archive::Format;
use std::path::{Path, PathBuf};

/// A name that does not exist yet in `dir`: "name.ext", "name (2).ext", …
pub fn free_name(dir: &Path, stem: &str, ext: &str) -> PathBuf {
    for n in 1..10_000 {
        let name = if n == 1 { format!("{stem}.{ext}") } else { format!("{stem} ({n}).{ext}") };
        let p = dir.join(name);
        if !p.exists() {
            return p;
        }
    }
    dir.join(format!("{stem}.{ext}"))
}

/// Compresses `sources` into an archive next to them; the name follows the single item or the folder.
pub fn compress(sources: &[PathBuf], dir: &Path, fmt: Format) -> Result<PathBuf, String> {
    let stem = match sources {
        // Folders keep what looks like an extension: "Project v1.2".
        [one] if one.is_dir() => one.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "archive".into()),
        [one] => one.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "archive".into()),
        _ => dir.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "archive".into()),
    };
    let dest = free_name(dir, &stem, fmt.extension());
    lbf_archive::create(sources, &dest, fmt, None, &mut |_, _| true).map_err(|e| e.to_string())?;
    Ok(dest)
}

/// Extracts an archive into a sensible folder next to it (no extra folder when it already has a single top folder).
pub fn extract_here(archive: &Path) -> Result<PathBuf, String> {
    let parent = archive.parent().ok_or("no folder")?;
    let entries = lbf_archive::list(archive, None).map_err(|e| e.to_string())?;
    let dest = lbf_archive::smart_dest(archive, &entries, parent);
    let report = lbf_archive::unpack(archive, &dest, None, &mut |_, _| true).map_err(|e| e.to_string())?;
    // Extracted straight into the parent: what appeared there (with a number if the name was taken).
    Ok(if dest == parent { report.top.unwrap_or(dest) } else { dest })
}

/// Only a placeholder is on this disk (OneDrive and others): reading it would download the whole file.
pub fn in_cloud(p: &Path) -> bool {
    use std::os::windows::fs::MetadataExt;
    const OFFLINE: u32 = 0x1000;
    const RECALL_ON_DATA_ACCESS: u32 = 0x40_0000;
    p.symlink_metadata().is_ok_and(|m| m.file_attributes() & (OFFLINE | RECALL_ON_DATA_ACCESS) != 0)
}

pub fn is_archive(p: &Path) -> bool {
    !in_cloud(p) && lbf_archive::detect(p).is_some()
}

/// Hashes of each file (CRC32, MD5, SHA-1, SHA-256, BLAKE3) as text ready to copy.
pub fn hashes(files: &[PathBuf]) -> String {
    use lbf_digest::Algorithm::*;
    let algos = [Crc32, Md5, Sha1, Sha256, Blake3];
    let mut out = String::new();
    for f in files.iter().filter(|f| f.is_file()) {
        out.push_str(&format!("{}\r\n", f.display()));
        match lbf_digest::hash_file(f, &algos, None, None) {
            Ok(ds) => {
                for d in ds {
                    out.push_str(&format!("  {:<8} {}\r\n", d.algorithm.name(), d.hex));
                }
            }
            Err(e) => out.push_str(&format!("  {e:?}\r\n")),
        }
        out.push_str("\r\n");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compress_extract_and_hash() {
        let base = std::env::temp_dir().join(format!("lbffiles-tools-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let src = base.join("پروژه");
        std::fs::create_dir_all(src.join("sub")).unwrap();
        std::fs::write(src.join("sub").join("a.txt"), b"hello").unwrap();
        let zip = compress(std::slice::from_ref(&src), &base, Format::Zip).unwrap();
        assert_eq!(zip.file_name().unwrap(), "پروژه.zip");
        assert_eq!(compress(std::slice::from_ref(&src), &base, Format::Zip).unwrap().file_name().unwrap(), "پروژه (2).zip");
        assert!(is_archive(&zip));
        std::fs::remove_dir_all(&src).unwrap();
        let out = extract_here(&zip).unwrap();
        assert_eq!(std::fs::read(out.join("sub").join("a.txt")).unwrap(), b"hello");
        let h = hashes(&[out.join("sub").join("a.txt")]);
        assert!(h.contains("2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"), "{h}"); // SHA-256 of "hello"
        let _ = std::fs::remove_dir_all(&base);
    }
}
