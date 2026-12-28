// SPDX-License-Identifier: MIT
//! Batch rename: simple rules with a live preview, applied as one undoable shell operation.

use std::collections::HashSet;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Case {
    #[default]
    Keep,
    Lower,
    Upper,
    /// First letter of each word upper-case.
    Title,
}

#[derive(Clone, Debug, Default)]
pub struct Rules {
    pub find: String,
    pub replace: String,
    /// `#` becomes the running number (padded to the count's width: 01…12).
    pub prefix: String,
    pub suffix: String,
    pub case: Case,
    /// Rules apply to the extension too (normally it is kept).
    pub with_ext: bool,
    pub start: usize,
}

fn numbered(s: &str, n: usize, width: usize) -> String {
    s.replace('#', &format!("{n:0width$}"))
}

fn cased(s: &str, c: Case) -> String {
    match c {
        Case::Keep => s.to_string(),
        Case::Lower => s.to_lowercase(),
        Case::Upper => s.to_uppercase(),
        Case::Title => {
            let mut out = String::with_capacity(s.len());
            let mut start = true;
            for ch in s.chars() {
                if start {
                    out.extend(ch.to_uppercase())
                } else {
                    out.extend(ch.to_lowercase())
                }
                start = !ch.is_alphanumeric();
            }
            out
        }
    }
}

/// The new name for each old name (same order); folders keep their whole name as the "stem".
pub fn preview(names: &[(String, bool)], r: &Rules) -> Vec<String> {
    let width = (r.start.max(1) + names.len()).to_string().len().max(2);
    names
        .iter()
        .enumerate()
        .map(|(i, (name, dir))| {
            let (stem, ext) = match name.rfind('.').filter(|&d| d > 0 && !dir && !r.with_ext) {
                Some(d) => (&name[..d], &name[d..]),
                None => (name.as_str(), ""),
            };
            let replaced = if r.find.is_empty() { stem.to_string() } else { stem.replace(&r.find, &r.replace) };
            let n = r.start.max(1) + i;
            let body = format!("{}{replaced}{}", numbered(&r.prefix, n, width), numbered(&r.suffix, n, width));
            format!("{}{ext}", cased(&body, r.case))
        })
        .collect()
}

/// Why a new name cannot be used (None = fine). `others` are names in the folder that are not being renamed.
pub fn problem(new: &str, taken: &HashSet<String>) -> Option<&'static str> {
    let t = new.trim();
    if t.is_empty() || t == "." || t == ".." {
        return Some("rename-empty");
    }
    if t.chars().any(|c| "\\/:*?\"<>|".contains(c) || (c as u32) < 32) || t.ends_with('.') || t.ends_with(' ') {
        return Some("rename-invalid");
    }
    if taken.contains(&t.to_lowercase()) {
        return Some("rename-duplicate");
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules_and_problems() {
        let names = vec![("IMG_0001.JPG".to_string(), false), ("IMG_0002.JPG".into(), false), ("سفر".into(), true)];
        let r = Rules { find: "IMG_".into(), replace: "Trip ".into(), prefix: "#-".into(), case: Case::Title, start: 1, ..Default::default() };
        assert_eq!(preview(&names, &r), vec!["01-Trip 0001.JPG", "02-Trip 0002.JPG", "03-سفر"]);
        let lower = Rules { case: Case::Lower, with_ext: true, ..Default::default() };
        assert_eq!(preview(&names, &lower)[0], "img_0001.jpg");
        let taken: HashSet<String> = ["other.txt".into()].into_iter().collect();
        assert_eq!(problem("a:b", &taken), Some("rename-invalid"));
        assert_eq!(problem("OTHER.txt", &taken), Some("rename-duplicate"));
        assert_eq!(problem("  ", &taken), Some("rename-empty"));
        assert_eq!(problem("fine.txt", &taken), None);
    }
}
