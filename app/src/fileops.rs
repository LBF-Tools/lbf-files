// SPDX-License-Identifier: MIT
//! Copy, move, delete and paste through `IFileOperation` — Windows' own engine, so progress, conflicts ("Replace or
//! skip"), the Recycle Bin and Ctrl+Z undo behave exactly as in Explorer. Optionally hands copies to LBF Copy.

use crate::shell::Pidl;
use std::path::{Path, PathBuf};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, IDataObject};
use windows::Win32::UI::Shell::*;
use windows::core::Interface;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Op {
    Copy,
    Move,
    /// To the Recycle Bin.
    Recycle,
    /// For good (Shift+Delete).
    Delete,
}

fn items(list: &[Pidl]) -> windows::core::Result<IShellItemArray> {
    let ptrs: Vec<_> = list.iter().map(Pidl::as_ptr).collect();
    // SAFETY: the PIDLs outlive the call.
    unsafe { SHCreateShellItemArrayFromIDLists(&ptrs) }
}

/// Runs one operation. `quiet` suppresses all UI (tests). Returns false when the user cancelled.
pub fn run(hwnd: HWND, op: Op, sources: &[Pidl], dest: Option<&Pidl>, quiet: bool) -> windows::core::Result<bool> {
    // SAFETY: COM calls on a freshly created file operation; all arguments are valid for the calls.
    unsafe {
        let fo: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
        if !hwnd.is_invalid() {
            fo.SetOwnerWindow(hwnd)?;
        }
        let mut flags = FOF_ALLOWUNDO.0 | FOFX_ADDUNDORECORD.0;
        match op {
            Op::Recycle => flags |= FOFX_RECYCLEONDELETE.0,
            Op::Delete => flags &= !FOF_ALLOWUNDO.0,
            _ => {}
        }
        if quiet {
            flags |= FOF_NO_UI.0;
        }
        fo.SetOperationFlags(FILEOPERATION_FLAGS(flags))?;
        let arr = items(sources)?;
        match op {
            Op::Copy | Op::Move => {
                let d: IShellItem = SHCreateItemFromIDList(dest.ok_or_else(|| windows::core::Error::from(windows::Win32::Foundation::E_INVALIDARG))?.as_ptr())?;
                if op == Op::Copy { fo.CopyItems(&arr, &d)? } else { fo.MoveItems(&arr, &d)? }
            }
            Op::Recycle | Op::Delete => fo.DeleteItems(&arr)?,
        }
        fo.PerformOperations()?;
        Ok(!fo.GetAnyOperationsAborted()?.as_bool())
    }
}

/// What is on the clipboard: files to paste, and whether they were cut (move) rather than copied.
pub fn clipboard() -> Option<(IDataObject, bool)> {
    use windows::Win32::System::Com::{DVASPECT_CONTENT, FORMATETC, TYMED_HGLOBAL};
    // SAFETY: reading the clipboard's data object; the HGLOBAL is locked and released.
    unsafe {
        let data = windows::Win32::System::Ole::OleGetClipboard().ok()?;
        let cf = windows::Win32::System::DataExchange::RegisterClipboardFormatW(windows::core::w!("Preferred DropEffect"));
        let fmt = FORMATETC { cfFormat: cf as u16, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 };
        let mut cut = false;
        if let Ok(mut m) = data.GetData(&fmt) {
            let g = m.u.hGlobal;
            let p = windows::Win32::System::Memory::GlobalLock(g) as *const u32;
            if !p.is_null() {
                cut = *p & 2 != 0; // DROPEFFECT_MOVE
                let _ = windows::Win32::System::Memory::GlobalUnlock(g);
            }
            windows::Win32::System::Ole::ReleaseStgMedium(&mut m);
        }
        // Only file lists can be pasted as files.
        (!lbf_shell::dataobject::paths(&data, 1).is_empty()).then_some((data, cut))
    }
}

/// Pastes the clipboard into `dest` (a cut is moved, as in Explorer).
pub fn paste(hwnd: HWND, dest: &Pidl) -> windows::core::Result<bool> {
    let Some((data, cut)) = clipboard() else { return Ok(false) };
    // SAFETY: as in `run`; IFileOperation accepts the clipboard's data object directly.
    unsafe {
        let fo: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
        fo.SetOwnerWindow(hwnd)?;
        fo.SetOperationFlags(FILEOPERATION_FLAGS(FOF_ALLOWUNDO.0 | FOFX_ADDUNDORECORD.0))?;
        let d: IShellItem = SHCreateItemFromIDList(dest.as_ptr())?;
        let unk = data.cast::<windows::core::IUnknown>()?;
        if cut {
            fo.MoveItems(&unk, &d)?
        } else {
            fo.CopyItems(&unk, &d)?
        }
        fo.PerformOperations()?;
        if cut {
            // A cut is pasted once.
            let _ = windows::Win32::System::Ole::OleSetClipboard(None);
        }
        Ok(!fo.GetAnyOperationsAborted()?.as_bool())
    }
}

/// LBF Copy, when installed next to LBF Files or on the PATH.
pub fn lbf_copy() -> Option<PathBuf> {
    let here = lbf_win::process::exe_dir().join("lbfcopy.exe");
    if here.is_file() {
        return Some(here);
    }
    std::env::var_os("PATH").and_then(|p| std::env::split_paths(&p).map(|d| d.join("lbfcopy.exe")).find(|f| f.is_file()))
}

/// Another LBF tool next to LBF Files (or on the PATH).
pub fn tool(exe: &str) -> Option<PathBuf> {
    let here = lbf_win::process::exe_dir().join(exe);
    if here.is_file() {
        return Some(here);
    }
    std::env::var_os("PATH").and_then(|p| std::env::split_paths(&p).map(|d| d.join(exe)).find(|f| f.is_file()))
}

/// Queues a copy or move in LBF Copy (verified copies, pause/resume, crash-safe).
pub fn with_lbf_copy(exe: &Path, op: Op, sources: &[PathBuf], dest: &Path) -> bool {
    let mut args = vec![if op == Op::Move { "move".to_string() } else { "copy".to_string() }];
    args.extend(sources.iter().map(|p| p.display().to_string()));
    args.push(dest.display().to_string());
    lbf_win::process::shell_execute(None, "open", &exe.display().to_string(), &args).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copy_move_delete_without_ui() {
        let _c = lbf_win::com::ComGuard::sta();
        let base = std::env::temp_dir().join(format!("lbffiles-fo-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (a, b) = (base.join("a"), base.join("b"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        std::fs::write(a.join("one.txt"), b"1").unwrap();
        std::fs::write(a.join("دو.txt"), b"2").unwrap();
        let p = |x: &Path| Pidl::from_path(x).unwrap();
        assert!(run(HWND::default(), Op::Copy, &[p(&a.join("one.txt")), p(&a.join("دو.txt"))], Some(&p(&b)), true).unwrap());
        assert!(b.join("one.txt").exists() && b.join("دو.txt").exists() && a.join("one.txt").exists());
        assert!(run(HWND::default(), Op::Move, &[p(&b.join("one.txt"))], Some(&p(&base)), true).unwrap());
        assert!(base.join("one.txt").exists() && !b.join("one.txt").exists());
        // Permanent delete (the Recycle Bin is not touched by tests).
        assert!(run(HWND::default(), Op::Delete, &[p(&base.join("one.txt"))], None, true).unwrap());
        assert!(!base.join("one.txt").exists());
        let _ = std::fs::remove_dir_all(&base);
    }
}

/// Renames several items as one undoable operation (pairs of item and new name).
pub fn rename_all(hwnd: HWND, items: &[(Pidl, String)], quiet: bool) -> windows::core::Result<bool> {
    // SAFETY: COM calls on a fresh file operation; strings and items outlive the call.
    unsafe {
        let fo: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
        if !hwnd.is_invalid() {
            fo.SetOwnerWindow(hwnd)?;
        }
        let mut flags = FOF_ALLOWUNDO.0 | FOFX_ADDUNDORECORD.0;
        if quiet {
            flags |= FOF_NO_UI.0;
        }
        fo.SetOperationFlags(FILEOPERATION_FLAGS(flags))?;
        for (item, name) in items {
            let si: IShellItem = SHCreateItemFromIDList(item.as_ptr())?;
            let w = lbf_win::wide(name);
            fo.RenameItem(&si, windows::core::PCWSTR(w.as_ptr()), None)?;
        }
        fo.PerformOperations()?;
        Ok(!fo.GetAnyOperationsAborted()?.as_bool())
    }
}

#[cfg(test)]
mod rename_tests {
    use super::*;

    #[test]
    fn renames_many_at_once() {
        let _c = lbf_win::com::ComGuard::sta();
        let d = std::env::temp_dir().join(format!("lbffiles-ren-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        for n in ["a.txt", "b.txt"] {
            std::fs::write(d.join(n), n).unwrap();
        }
        let items: Vec<(Pidl, String)> =
            [("a.txt", "01 الف.txt"), ("b.txt", "02 ب.txt")].iter().map(|(o, n)| (Pidl::from_path(&d.join(o)).unwrap(), n.to_string())).collect();
        assert!(rename_all(HWND::default(), &items, true).unwrap());
        assert!(d.join("01 الف.txt").exists() && d.join("02 ب.txt").exists() && !d.join("a.txt").exists());
        let _ = std::fs::remove_dir_all(&d);
    }
}
