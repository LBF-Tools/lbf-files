// SPDX-License-Identifier: MIT
//! LBF Files — a fast file manager on the Windows shell namespace.
//!
//! `lbffiles [folder …]`
#![windows_subsystem = "windows"]

mod batch;
mod batch_ui;
mod cols;
mod fileops;
mod gui;
mod ops;
mod preview;
mod register;
mod shell;
mod thumbs;
mod tools;

use lbf_core::{AppPaths, CommonSettings, ToolInfo, settings as cfg};

pub const TOOL: ToolInfo = ToolInfo { id: "files", name: "LBF Files", version: env!("CARGO_PKG_VERSION") };
pub const WINDOW_CLASS: &str = "LBF.Files.Main";
const FTL: &[(&str, &str)] = &[("en", include_str!("../i18n/en/lbffiles.ftl")), ("fa", include_str!("../i18n/fa/lbffiles.ftl"))];

fn main() {
    let args: Vec<String> = std::env::args().skip(1).filter(|a| !a.starts_with("--")).collect();
    let paths = AppPaths::new(TOOL.id);
    let mut common: CommonSettings = cfg::load(&paths.common_file);
    if let Ok(l) = std::env::var("LBF_LANG") {
        common.language = Some(l);
    }
    match std::env::var("LBF_THEME").as_deref() {
        Ok("dark") => common.theme = lbf_core::ThemePref::Dark,
        Ok("light") => common.theme = lbf_core::ThemePref::Light,
        _ => {}
    }
    lbf_i18n::init(FTL, common.language.as_deref());
    lbf_core::crash::install(TOOL, &paths);
    // Escape hatch: undo "open folders in LBF Files" without starting the window.
    if std::env::args().any(|a| a == "--unregister") {
        let _ = register::remove_all(register::CLASSES);
        return;
    }
    // OLE (not just COM): drag and drop and the clipboard verbs need it.
    // SAFETY: once, on the UI thread, before any window exists.
    unsafe {
        let _ = windows::Win32::System::Ole::OleInitialize(None);
    }
    lbf_ui::init(common.theme);
    gui::run(paths, args);
}
