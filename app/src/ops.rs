// SPDX-License-Identifier: MIT
//! What you can do with items: the native context menu (with "Open with", "Send to" and other submenus working),
//! shell verbs by name (copy, cut, paste, delete, properties), opening, renaming, new folders, and drag and drop.
//! Everything goes through the shell, so it behaves exactly like Explorer (undo, conflicts, Recycle Bin, progress).

use crate::shell::{Child, Pidl};
use std::cell::RefCell;
use std::rc::Rc;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, POINTL, WPARAM};
use windows::Win32::System::Com::IDataObject;
use windows::Win32::System::Ole::{DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_MOVE, DROPEFFECT_NONE, IDropTarget, IDropTarget_Impl};
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCSTR, PCWSTR, implement};

const CMIC_MASK_UNICODE: u32 = 0x4000;
const CMIC_MASK_SHIFT_DOWN: u32 = 0x1000_0000;
const CMIC_MASK_CONTROL_DOWN: u32 = 0x4000_0000;
const FIRST_CMD: u32 = 1;
const LAST_CMD: u32 = 0x7FFF;

thread_local! {
    /// The context menu being shown, so owner-drawn submenus ("Open with", "Send to") can be filled in.
    static ACTIVE: RefCell<Option<IContextMenu>> = const { RefCell::new(None) };
}

/// Relative IDs of named items inside a folder.
pub fn children(folder: &IShellFolder, names: &[String]) -> Vec<Child> {
    names
        .iter()
        .filter_map(|n| {
            let w = lbf_win::wide(n);
            let mut p = std::ptr::null_mut();
            // SAFETY: parsing a child name relative to the folder; the PIDL is owned by the Child.
            unsafe {
                folder.ParseDisplayName(HWND::default(), None, PCWSTR(w.as_ptr()), None, &mut p, std::ptr::null_mut()).ok()?;
                crate::shell::Pidl::from_raw(p).and_then(|abs| abs.last_child().map(|c| (c, abs)).map(|(c, _)| c))
            }
        })
        .collect()
}

fn menu_object(hwnd: HWND, folder: &IShellFolder, items: &[Child]) -> Option<IContextMenu> {
    let ptrs: Vec<_> = items.iter().map(Child::as_ptr).collect();
    // SAFETY: COM calls on a valid folder; the PIDLs outlive the call.
    unsafe { if ptrs.is_empty() { folder.CreateViewObject::<IContextMenu>(hwnd).ok() } else { folder.GetUIObjectOf::<IContextMenu>(hwnd, &ptrs, None).ok() } }
}

fn invoke(cm: &IContextMenu, hwnd: HWND, verb_id: Option<u32>, verb: &str, at: POINT) -> windows::core::Result<()> {
    let a: Vec<u8> = verb.bytes().chain(std::iter::once(0)).collect();
    let w = lbf_win::wide(verb);
    // SAFETY: the info struct and its strings live for the call.
    unsafe {
        let shift = windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(0x10) < 0;
        let ctrl = windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(0x11) < 0;
        let mut ci = CMINVOKECOMMANDINFOEX {
            cbSize: std::mem::size_of::<CMINVOKECOMMANDINFOEX>() as u32,
            fMask: CMIC_MASK_UNICODE | CMIC_MASK_PTINVOKE | if shift { CMIC_MASK_SHIFT_DOWN } else { 0 } | if ctrl { CMIC_MASK_CONTROL_DOWN } else { 0 },
            hwnd,
            nShow: SW_SHOWNORMAL.0,
            ptInvoke: at,
            ..Default::default()
        };
        match verb_id {
            Some(id) => {
                ci.lpVerb = PCSTR(id as usize as *const u8);
                ci.lpVerbW = PCWSTR(id as usize as *const u16);
            }
            None => {
                ci.lpVerb = PCSTR(a.as_ptr());
                ci.lpVerbW = PCWSTR(w.as_ptr());
            }
        }
        cm.InvokeCommand(&ci as *const _ as *const CMINVOKECOMMANDINFO)
    }
}

/// What the user picked in [`context_menu`] that the caller has to carry out.
pub enum Choice {
    /// Rename in place (the shell cannot reach into our list).
    Rename,
    /// One of the caller's own items.
    Ours(u16),
}

/// First command id for the caller's own items (the shell's use 1…0x7FFF).
pub const OURS: u16 = 0x8000;

/// Shows the context menu of `items` (or of the folder background when empty) at screen point `at`, with the
/// caller's own `extra` items (ids from [`OURS`]) on top.
pub fn context_menu(hwnd: HWND, folder: &IShellFolder, items: &[Child], at: POINT, extended: bool, extra: &[(u16, String)]) -> Option<Choice> {
    let cm = menu_object(hwnd, folder, items)?;
    // SAFETY: menu handle created and destroyed here; the context menu object fills it.
    unsafe {
        let menu = CreatePopupMenu().ok()?;
        let mut flags = CMF_NORMAL | CMF_CANRENAME | CMF_EXPLORE;
        if extended {
            flags |= CMF_EXTENDEDVERBS;
        }
        if cm.QueryContextMenu(menu, 0, FIRST_CMD, LAST_CMD, flags).is_err() {
            let _ = DestroyMenu(menu);
            return None;
        }
        for (i, (id, text)) in extra.iter().enumerate() {
            let w = lbf_win::wide(text);
            let _ = InsertMenuW(menu, i as u32, MF_BYPOSITION | MF_STRING, *id as usize, PCWSTR(w.as_ptr()));
        }
        if !extra.is_empty() {
            let _ = InsertMenuW(menu, extra.len() as u32, MF_BYPOSITION | MF_SEPARATOR, 0, PCWSTR::null());
        }
        ACTIVE.with(|a| *a.borrow_mut() = Some(cm.clone()));
        let cmd = TrackPopupMenuEx(menu, (TPM_RETURNCMD | TPM_RIGHTBUTTON).0, at.x, at.y, hwnd, None).0 as u32;
        ACTIVE.with(|a| *a.borrow_mut() = None);
        let _ = DestroyMenu(menu);
        if cmd >= OURS as u32 {
            return Some(Choice::Ours(cmd as u16));
        }
        if cmd < FIRST_CMD {
            return None;
        }
        let id = cmd - FIRST_CMD;
        let mut verb = [0u8; 64];
        let v = if cm.GetCommandString(id as usize, GCS_VERBA, None, windows::core::PSTR(verb.as_mut_ptr()), verb.len() as u32).is_ok() {
            String::from_utf8_lossy(&verb[..verb.iter().position(|b| *b == 0).unwrap_or(0)]).to_lowercase()
        } else {
            String::new()
        };
        // Renaming in place is the view's job (the shell cannot reach into our list).
        if v == "rename" {
            return Some(Choice::Rename);
        }
        let _ = invoke(&cm, hwnd, Some(id), "", at);
        None
    }
}

/// Lets the shell's owner-drawn submenus draw themselves while [`context_menu`] is open.
pub fn menu_message(msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
    if !matches!(msg, WM_INITMENUPOPUP | WM_DRAWITEM | WM_MEASUREITEM | WM_MENUCHAR) {
        return None;
    }
    ACTIVE.with(|a| {
        let cm = a.borrow().clone()?;
        let mut r = LRESULT(0);
        // SAFETY: forwarding a menu message to the menu that created the items.
        unsafe {
            if let Ok(c3) = windows::core::Interface::cast::<IContextMenu3>(&cm) {
                c3.HandleMenuMsg2(msg, wparam, lparam, Some(&mut r)).ok()?;
                return Some(r);
            }
            let c2 = windows::core::Interface::cast::<IContextMenu2>(&cm).ok()?;
            c2.HandleMenuMsg(msg, wparam, lparam).ok()?;
        }
        Some(r)
    })
}

/// Runs a canonical verb ("copy", "cut", "paste", "delete", "properties", "open") on items or the folder itself.
pub fn verb(hwnd: HWND, folder: &IShellFolder, items: &[Child], verb: &str) -> windows::core::Result<()> {
    let cm = menu_object(hwnd, folder, items).ok_or_else(|| windows::core::Error::from(windows::Win32::Foundation::E_FAIL))?;
    // SAFETY: some handlers only accept string verbs after QueryContextMenu; the menu is discarded.
    unsafe {
        let menu = CreatePopupMenu()?;
        let _ = cm.QueryContextMenu(menu, 0, FIRST_CMD, LAST_CMD, CMF_NORMAL);
        let r = invoke(&cm, hwnd, None, verb, POINT::default());
        let _ = DestroyMenu(menu);
        r
    }
}

/// Opens an item with its default action (folders are handled by the caller).
pub fn open(hwnd: HWND, item: &Pidl) -> bool {
    let mut ei = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_IDLIST | SEE_MASK_FLAG_NO_UI,
        hwnd,
        lpIDList: item.as_ptr() as *mut _,
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    // SAFETY: the info struct lives for the call; the PIDL is valid.
    unsafe { ShellExecuteExW(&mut ei).is_ok() }
}

/// Renames an item in place (the shell handles conflicts and undo).
///
/// `exact`: `new_name` is the full file name, extension included (disk folders, where the list shows real
/// file names). Without it the name is taken "for editing", and when Explorer hides known extensions the
/// shell keeps the old one: renaming `a.txt` to `b.txt` would give `b.txt.txt`.
pub fn rename(hwnd: HWND, folder: &IShellFolder, item: &Child, new_name: &str, exact: bool) -> windows::core::Result<()> {
    let w = lbf_win::wide(new_name);
    let kind = if exact { SHGDN_FORPARSING } else { SHGDN_FOREDITING };
    // SAFETY: valid folder and child.
    unsafe { folder.SetNameOf(Some(hwnd), item.as_ptr(), PCWSTR(w.as_ptr()), SHGDNF(SHGDN_INFOLDER.0 | kind.0), None) }
}

/// Creates "New folder", "New folder (2)", … in a disk folder and returns its name.
pub fn new_folder(dir: &std::path::Path, base: &str) -> Option<String> {
    for n in 1..1000 {
        let name = if n == 1 { base.to_string() } else { format!("{base} ({n})") };
        let p = dir.join(&name);
        if !p.exists() {
            return std::fs::create_dir(&p).ok().map(|_| name);
        }
    }
    None
}

/// Starts dragging items out of the view (copy, move or link — the target decides, as in Explorer).
pub fn drag(hwnd: HWND, folder: &IShellFolder, items: &[Child]) {
    let ptrs: Vec<_> = items.iter().map(Child::as_ptr).collect();
    if ptrs.is_empty() {
        return;
    }
    // SAFETY: data object from the folder; SHDoDragDrop provides the drag source and runs the modal loop.
    unsafe {
        if let Ok(data) = folder.GetUIObjectOf::<IDataObject>(hwnd, &ptrs, None) {
            let _ = SHDoDragDrop(Some(hwnd), &data, None, DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK);
        }
    }
}

/// What the drop target needs to know about the view, kept up to date by the window.
#[derive(Default)]
pub struct DropInfo {
    pub folder: Option<Pidl>,
    pub list: HWND,
    /// Names and folder-ness of the rows, in view order (dropping onto a folder row drops into it).
    pub rows: Vec<(String, bool)>,
}

/// Forwards drag and drop to the shell's own drop target for the folder (or the folder row under the cursor).
/// State that is only ever touched on the UI thread.
pub struct UiOnly<T>(T);
// SAFETY: OLE calls a drop target only on the thread that registered it (the UI thread), and the window owns the
// other reference on that same thread; nothing here crosses threads.
unsafe impl<T> Send for UiOnly<T> {}
// SAFETY: see above.
unsafe impl<T> Sync for UiOnly<T> {}
impl<T> std::ops::Deref for UiOnly<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.0
    }
}

/// The shell drop target in use, and the folder row it belongs to (None: the folder itself).
type Current = (IDropTarget, Option<usize>);

#[implement(IDropTarget)]
pub struct DropTarget {
    info: UiOnly<Rc<RefCell<DropInfo>>>,
    data: UiOnly<RefCell<Option<IDataObject>>>,
    target: UiOnly<RefCell<Option<Current>>>,
}

impl DropTarget {
    pub fn create(info: Rc<RefCell<DropInfo>>) -> IDropTarget {
        DropTarget { info: UiOnly(info), data: UiOnly(RefCell::new(None)), target: UiOnly(RefCell::new(None)) }.into()
    }

    /// The row under a screen point, if it is a folder.
    fn folder_row(&self, pt: &POINTL) -> Option<usize> {
        use windows::Win32::UI::Controls::{LVHITTESTINFO, LVM_HITTEST};
        let info = self.info.borrow();
        let mut p = POINT { x: pt.x, y: pt.y };
        // SAFETY: hit test on our own list view.
        unsafe {
            let _ = windows::Win32::Graphics::Gdi::ScreenToClient(info.list, &mut p);
            let mut hit = LVHITTESTINFO { pt: p, ..Default::default() };
            let i = SendMessageW(info.list, LVM_HITTEST, None, Some(LPARAM(&mut hit as *mut _ as isize))).0;
            (i >= 0 && info.rows.get(i as usize).is_some_and(|r| r.1)).then_some(i as usize)
        }
    }

    fn resolve(&self, row: Option<usize>) -> Option<IDropTarget> {
        let info = self.info.borrow();
        let at = info.folder.as_ref()?;
        let folder = at.folder()?;
        // SAFETY: shell drop targets for the folder or one child folder.
        unsafe {
            match row {
                Some(r) => {
                    let kids = children(&folder, &[info.rows[r].0.clone()]);
                    let ptrs: Vec<_> = kids.iter().map(Child::as_ptr).collect();
                    folder.GetUIObjectOf::<IDropTarget>(info.list, &ptrs, None).ok()
                }
                None => folder.CreateViewObject::<IDropTarget>(info.list).ok(),
            }
        }
    }

    /// Switches to the drop target under the cursor (entering the new one, leaving the old one).
    fn track(&self, keys: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> windows::core::Result<()> {
        let row = self.folder_row(pt);
        let same = self.target.borrow().as_ref().is_some_and(|(_, r)| *r == row);
        // SAFETY: forwarding to shell drop targets with the caller's arguments.
        unsafe {
            if !same {
                if let Some((old, _)) = self.target.borrow_mut().take() {
                    let _ = old.DragLeave();
                }
                if let (Some(t), Some(d)) = (self.resolve(row), self.data.borrow().clone()) {
                    let mut e = *effect;
                    t.DragEnter(&d, keys, *pt, &mut e)?;
                    *self.target.borrow_mut() = Some((t, row));
                }
            }
            match self.target.borrow().as_ref() {
                Some((t, _)) => t.DragOver(keys, *pt, effect),
                None => {
                    *effect = DROPEFFECT_NONE;
                    Ok(())
                }
            }
        }
    }
}

impl IDropTarget_Impl for DropTarget_Impl {
    fn DragEnter(&self, data: windows::core::Ref<IDataObject>, keys: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> windows::core::Result<()> {
        *self.data.borrow_mut() = data.ok().ok().cloned();
        *self.target.borrow_mut() = None;
        self.track(keys, pt, effect)
    }

    fn DragOver(&self, keys: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> windows::core::Result<()> {
        self.track(keys, pt, effect)
    }

    fn DragLeave(&self) -> windows::core::Result<()> {
        if let Some((t, _)) = self.target.borrow_mut().take() {
            // SAFETY: forwarding.
            unsafe {
                let _ = t.DragLeave();
            }
        }
        *self.data.borrow_mut() = None;
        Ok(())
    }

    fn Drop(&self, data: windows::core::Ref<IDataObject>, keys: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> windows::core::Result<()> {
        let t = self.target.borrow_mut().take();
        *self.data.borrow_mut() = None;
        match (t, data.ok()) {
            // SAFETY: forwarding the drop to the shell target that accepted the drag.
            (Some((t, _)), Ok(d)) => unsafe { t.Drop(d, keys, *pt, effect) },
            _ => {
                // SAFETY: plain out-parameter write.
                unsafe { *effect = DROPEFFECT_NONE };
                Ok(())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verbs_rename_and_new_folder_on_a_scratch_folder() {
        let _c = lbf_win::com::ComGuard::sta();
        let dir = std::env::temp_dir().join(format!("lbffiles-ops-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.txt"), b"x").unwrap();
        let at = Pidl::from_path(&dir).unwrap();
        let folder = at.folder().unwrap();
        // New folder names count up like Explorer's.
        assert_eq!(new_folder(&dir, "New folder").as_deref(), Some("New folder"));
        assert_eq!(new_folder(&dir, "New folder").as_deref(), Some("New folder (2)"));
        // Rename through the shell.
        let kids = children(&folder, &["a.txt".into()]);
        assert_eq!(kids.len(), 1);
        rename(HWND::default(), &folder, &kids[0], "b.txt", true).unwrap();
        assert!(dir.join("b.txt").exists() && !dir.join("a.txt").exists());
        // (Verbs such as copy are not run here: they would touch the real clipboard.)
        assert!(menu_object(HWND::default(), &folder, &children(&folder, &["b.txt".into()])).is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
