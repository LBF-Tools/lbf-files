// SPDX-License-Identifier: MIT
//! The columns of the details view: which exist, their names in settings, and default widths.

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Col {
    Name,
    Modified,
    Type,
    Size,
    /// Search results only.
    Folder,
    Created,
    Attributes,
    Extension,
}

impl Col {
    /// Columns you can switch on and off (Name is always there; Folder comes with search results).
    pub const OPTIONAL: [Col; 6] = [Col::Modified, Col::Type, Col::Size, Col::Created, Col::Attributes, Col::Extension];
    pub const DEFAULT: [Col; 4] = [Col::Name, Col::Modified, Col::Type, Col::Size];

    pub fn key(self) -> &'static str {
        match self {
            Col::Name => "name",
            Col::Modified => "modified",
            Col::Type => "type",
            Col::Size => "size",
            Col::Folder => "folder",
            Col::Created => "created",
            Col::Attributes => "attributes",
            Col::Extension => "extension",
        }
    }

    pub fn from_key(k: &str) -> Option<Col> {
        [Col::Name, Col::Modified, Col::Type, Col::Size, Col::Folder, Col::Created, Col::Attributes, Col::Extension].into_iter().find(|c| c.key() == k)
    }

    /// The column title's string id.
    pub fn title(self) -> String {
        format!("col-{}", self.key())
    }

    /// Default width in 96-DPI pixels.
    pub fn width(self) -> i32 {
        match self {
            Col::Name => 300,
            Col::Modified | Col::Created => 140,
            Col::Type => 150,
            Col::Size => 90,
            Col::Folder => 260,
            Col::Attributes => 80,
            Col::Extension => 70,
        }
    }

    pub fn right_aligned(self) -> bool {
        self == Col::Size
    }
}

/// Visible columns from settings (Name always first; unknown names dropped; duplicates removed).
pub fn from_settings(keys: &[String]) -> Vec<Col> {
    let mut v = vec![Col::Name];
    for c in keys.iter().filter_map(|k| Col::from_key(k)) {
        if c != Col::Folder && !v.contains(&c) {
            v.push(c);
        }
    }
    if keys.is_empty() {
        return Col::DEFAULT.to_vec();
    }
    v
}

/// Attributes the way Explorer's column shows them: R H S A C E …
pub fn attr_letters(a: u32) -> String {
    [(0x1, 'R'), (0x2, 'H'), (0x4, 'S'), (0x20, 'A'), (0x800, 'C'), (0x4000, 'E'), (0x400, 'L'), (0x1000, 'O')]
        .iter()
        .filter(|(bit, _)| a & bit != 0)
        .map(|(_, c)| *c)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_and_letters() {
        assert_eq!(from_settings(&[]), Col::DEFAULT.to_vec());
        assert_eq!(from_settings(&["size".into(), "bogus".into(), "folder".into(), "size".into(), "created".into()]), vec![Col::Name, Col::Size, Col::Created]);
        assert_eq!(attr_letters(0x21), "RA");
        assert_eq!(attr_letters(0x406), "HSL");
    }
}
