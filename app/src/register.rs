// SPDX-License-Identifier: MIT
//! Opt-in, reversible "open folders in LBF Files" — per user (HKCU), nothing system-wide.
//!
//! * The verb: "Open in LBF Files" on folders and drives (`Directory\shell\lbffiles`, `Drive\shell\lbffiles`).
//! * Optionally the default: `Directory\shell` and `Drive\shell` default to that verb, so double-clicking a folder
//!   (on the desktop, in Explorer, from other apps) opens LBF Files. Turning it off removes only what was written
//!   here — a default another tool set is never touched.
//!
//! Explorer itself still opens for Win+E and its taskbar button.

use lbf_win::registry::{HKEY_CURRENT_USER, RegKey, delete_tree, read_string};
use std::path::Path;

pub const VERB: &str = "lbffiles";
/// Where classes live for the current user.
pub const CLASSES: &str = r"Software\Classes";
const TARGETS: [&str; 2] = ["Directory", "Drive"];

fn command_for(exe: &Path) -> String {
    format!("\"{}\" \"%1\"", exe.display())
}

/// Adds "Open in LBF Files" to folder and drive menus (pointing at `exe`).
pub fn add_verb(base: &str, exe: &Path, label: &str) -> windows::core::Result<()> {
    for t in TARGETS {
        let k = RegKey::create(HKEY_CURRENT_USER, &format!(r"{base}\{t}\shell\{VERB}"))?;
        k.set_string("", label)?;
        k.set_string("Icon", &format!("\"{}\",0", exe.display()))?;
        RegKey::create(HKEY_CURRENT_USER, &format!(r"{base}\{t}\shell\{VERB}\command"))?.set_string("", &command_for(exe))?;
    }
    lbf_shell::register::notify_assoc_changed();
    Ok(())
}

pub fn has_verb(base: &str) -> bool {
    read_string(HKEY_CURRENT_USER, &format!(r"{base}\Directory\shell\{VERB}\command"), "").is_some()
}

/// Makes the verb the default for folders and drives (or stops being the default).
pub fn set_default(base: &str, on: bool) -> windows::core::Result<()> {
    for t in TARGETS {
        let k = RegKey::create(HKEY_CURRENT_USER, &format!(r"{base}\{t}\shell"))?;
        if on {
            k.set_string("", VERB)?;
        } else if k.get_string("")?.as_deref() == Some(VERB) {
            k.delete_value("")?;
        }
    }
    lbf_shell::register::notify_assoc_changed();
    Ok(())
}

pub fn is_default(base: &str) -> bool {
    read_string(HKEY_CURRENT_USER, &format!(r"{base}\Directory\shell"), "").as_deref() == Some(VERB)
}

/// Removes everything this module ever wrote.
pub fn remove_all(base: &str) -> windows::core::Result<()> {
    set_default(base, false)?;
    for t in TARGETS {
        let _ = delete_tree(HKEY_CURRENT_USER, &format!(r"{base}\{t}\shell\{VERB}"));
    }
    lbf_shell::register::notify_assoc_changed();
    Ok(())
}

/// If LBF Files moved (update, new folder), keeps the registered command pointing at this copy.
pub fn follow_exe(base: &str, exe: &Path, label: &str) {
    if let Some(cmd) = read_string(HKEY_CURRENT_USER, &format!(r"{base}\Directory\shell\{VERB}\command"), "")
        && cmd != command_for(exe)
    {
        let _ = add_verb(base, exe, label);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn add_default_and_undo_in_a_scratch_key() {
        // Never the real Software\Classes in tests.
        let base = format!(r"Software\LBF Tools\Test\Classes-{}", std::process::id());
        let exe = Path::new(r"C:\Tools\lbffiles.exe");
        add_verb(&base, exe, "Open in LBF Files").unwrap();
        assert!(has_verb(&base) && !is_default(&base));
        assert_eq!(read_string(HKEY_CURRENT_USER, &format!(r"{base}\Drive\shell\lbffiles\command"), "").unwrap(), r#""C:\Tools\lbffiles.exe" "%1""#);
        set_default(&base, true).unwrap();
        assert!(is_default(&base));
        // Turning it off never removes a default someone else set.
        RegKey::create(HKEY_CURRENT_USER, &format!(r"{base}\Drive\shell")).unwrap().set_string("", "other-tool").unwrap();
        set_default(&base, false).unwrap();
        assert!(!is_default(&base));
        assert_eq!(read_string(HKEY_CURRENT_USER, &format!(r"{base}\Drive\shell"), "").as_deref(), Some("other-tool"));
        // Moving the exe updates the command.
        follow_exe(&base, Path::new(r"D:\New\lbffiles.exe"), "Open in LBF Files");
        assert!(read_string(HKEY_CURRENT_USER, &format!(r"{base}\Directory\shell\lbffiles\command"), "").unwrap().starts_with(r#""D:\New"#));
        remove_all(&base).unwrap();
        assert!(!has_verb(&base));
        let _ = delete_tree(HKEY_CURRENT_USER, &format!(r"Software\LBF Tools\Test\Classes-{}", std::process::id()));
    }
}
