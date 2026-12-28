// SPDX-License-Identifier: MIT
//! The Shell namespace: item IDs (PIDLs), parsing, names, and listing a folder — disk folders through a fast
//! FindFirstFileEx path, everything else (This PC, Recycle Bin, zip folders, phones, network) through IShellFolder.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::OnceLock;
use windows::Win32::Foundation::HWND;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::SystemServices::{SFGAO_FOLDER, SFGAO_HIDDEN, SFGAO_STREAM};
use windows::Win32::UI::Shell::Common::{ITEMIDLIST, STRRET};
use windows::Win32::UI::Shell::*;
use windows::core::{PCWSTR, PWSTR};

/// An owned, absolute item ID list.
pub struct Pidl(*mut ITEMIDLIST);

// SAFETY: a PIDL is a plain memory block owned by this value; the shell allows using it from any thread.
unsafe impl Send for Pidl {}
// SAFETY: shared references only read the block.
unsafe impl Sync for Pidl {}

impl Drop for Pidl {
    fn drop(&mut self) {
        // SAFETY: we own the allocation.
        unsafe { ILFree(Some(self.0)) }
    }
}

impl Clone for Pidl {
    fn clone(&self) -> Pidl {
        // SAFETY: cloning a valid PIDL.
        Pidl(unsafe { ILClone(self.0) })
    }
}

impl PartialEq for Pidl {
    /// The same place: identical IDs, or (like `shell:Downloads` and its path) the same parsing name.
    fn eq(&self, o: &Pidl) -> bool {
        // SAFETY: both valid.
        let same = unsafe { ILIsEqual(self.0, o.0).as_bool() };
        same || self.parsing_name().eq_ignore_ascii_case(&o.parsing_name())
    }
}

impl std::fmt::Debug for Pidl {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Pidl({})", self.parsing_name())
    }
}

fn take_pwstr(p: PWSTR) -> String {
    // SAFETY: a CoTaskMem string from the shell, freed after copying.
    unsafe {
        let s = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.0 as *const _));
        s
    }
}

impl Pidl {
    pub fn as_ptr(&self) -> *const ITEMIDLIST {
        self.0
    }

    /// Takes ownership of a shell-allocated PIDL.
    ///
    /// # Safety
    /// `p` must be a valid absolute PIDL allocated with the shell allocator and not owned elsewhere.
    pub unsafe fn from_raw(p: *mut ITEMIDLIST) -> Option<Pidl> {
        (!p.is_null()).then_some(Pidl(p))
    }

    /// The desktop (namespace root).
    pub fn desktop() -> Pidl {
        // SAFETY: an empty ID list (two zero bytes) is the desktop; ILClone copies it into a proper allocation.
        unsafe {
            let empty = [0u8; 2];
            Pidl(ILClone(empty.as_ptr() as *const ITEMIDLIST))
        }
    }

    /// A path, `shell:` name (`shell:Downloads`, `shell:RecycleBinFolder`), or `::{CLSID}` string.
    pub fn parse(s: &str) -> Option<Pidl> {
        let w = lbf_win::wide(s.trim());
        let mut p = std::ptr::null_mut();
        // SAFETY: valid string; the result is owned by the returned Pidl.
        unsafe {
            SHParseDisplayName(PCWSTR(w.as_ptr()), None, &mut p, 0, None).ok()?;
            Pidl::from_raw(p)
        }
    }

    pub fn from_path(p: &Path) -> Option<Pidl> {
        Pidl::parse(&p.display().to_string())
    }

    fn name(&self, kind: SIGDN) -> String {
        // SAFETY: valid PIDL.
        unsafe { SHGetNameFromIDList(self.0, kind).map(take_pwstr).unwrap_or_default() }
    }

    /// What Explorer shows (e.g. "Downloads", "This PC", "Local Disk (C:)").
    pub fn display_name(&self) -> String {
        self.name(SIGDN_NORMALDISPLAY)
    }

    /// A string that parses back to the same item (a path, or `::{…}` for virtual folders).
    pub fn parsing_name(&self) -> String {
        self.name(SIGDN_DESKTOPABSOLUTEPARSING)
    }

    /// For the address bar: a path when there is one, else the friendly name.
    pub fn editing_name(&self) -> String {
        self.fs_path().map(|p| p.display().to_string()).unwrap_or_else(|| self.name(SIGDN_DESKTOPABSOLUTEEDITING))
    }

    pub fn fs_path(&self) -> Option<PathBuf> {
        let mut buf = [0u16; 260];
        // SAFETY: valid PIDL, fixed buffer.
        let ok = unsafe { SHGetPathFromIDListW(self.0, &mut buf).as_bool() };
        let s = lbf_win::from_wide(&buf);
        // Long paths do not fit MAX_PATH: fall back to the parsing name when it is a path.
        if ok && !s.is_empty() {
            return Some(PathBuf::from(s));
        }
        let p = self.parsing_name();
        (p.len() > 2 && p.as_bytes()[1] == b':' && !p.starts_with("::")).then(|| PathBuf::from(p))
    }

    pub fn is_desktop(&self) -> bool {
        // SAFETY: reading the first two bytes (cb) of a valid list.
        unsafe { *(self.0 as *const u16) == 0 }
    }

    pub fn parent(&self) -> Option<Pidl> {
        if self.is_desktop() {
            return None;
        }
        let p = self.clone();
        // SAFETY: trimming our own copy.
        unsafe {
            let _ = ILRemoveLastID(Some(p.0));
        }
        Some(p)
    }

    /// `self` + a child (relative) ID.
    pub fn join(&self, child: &Child) -> Pidl {
        // SAFETY: both valid; ILCombine allocates a new list.
        Pidl(unsafe { ILCombine(Some(self.0), Some(child.0)) })
    }

    /// The chain of ancestors, root first (for the breadcrumb bar).
    pub fn ancestry(&self) -> Vec<Pidl> {
        let mut v = vec![self.clone()];
        while let Some(p) = v.last().and_then(Pidl::parent) {
            v.push(p);
        }
        v.reverse();
        v
    }

    pub fn last_child(&self) -> Option<Child> {
        if self.is_desktop() {
            return None;
        }
        // SAFETY: ILFindLastID points into our list; cloning just that item gives a one-item relative list.
        unsafe { Some(Child(ILClone(ILFindLastID(self.0)))) }
    }

    pub fn folder(&self) -> Option<IShellFolder> {
        // SAFETY: binding a valid absolute PIDL from the desktop.
        unsafe {
            if self.is_desktop() {
                return SHGetDesktopFolder().ok();
            }
            SHBindToObject::<_, _, IShellFolder>(None, self.0, None).ok()
        }
    }
}

/// An owned, single-level (relative) item ID.
pub struct Child(*mut ITEMIDLIST);
// SAFETY: as for Pidl.
unsafe impl Send for Child {}
// SAFETY: as for Pidl.
unsafe impl Sync for Child {}
impl Drop for Child {
    fn drop(&mut self) {
        // SAFETY: owned.
        unsafe { ILFree(Some(self.0)) }
    }
}
impl Clone for Child {
    fn clone(&self) -> Child {
        // SAFETY: valid.
        Child(unsafe { ILClone(self.0) })
    }
}
impl Child {
    pub fn as_ptr(&self) -> *const ITEMIDLIST {
        self.0
    }
}

// ---- listing -------------------------------------------------------------------

#[derive(Clone)]
pub struct Entry {
    pub name: String,
    pub dir: bool,
    pub hidden: bool,
    pub size: Option<u64>,
    /// FILETIME ticks (0 = unknown).
    pub mtime: u64,
    /// Created, FILETIME ticks (0 = unknown).
    pub ctime: u64,
    /// FILE_ATTRIBUTE_* bits (0 = unknown).
    pub attrs: u32,
    pub kind: String,
    /// System image list index (-1: not resolved yet).
    pub icon: i32,
    /// Relative ID inside the listed folder (always set for virtual folders; for disk folders made on demand).
    pub child: Option<Child>,
    /// Full path, for search results (whose items live in many folders).
    pub full: Option<PathBuf>,
}

pub struct Listing {
    pub entries: Vec<Entry>,
    /// The folder lives on disk (fast path used; children made from paths when needed).
    pub on_disk: bool,
}

/// Type names ("Text Document") and generic icons per extension, cached.
pub fn by_extension(name: &str, dir: bool) -> (String, i32) {
    static CACHE: OnceLock<Mutex<HashMap<String, (String, i32)>>> = OnceLock::new();
    let ext = if dir {
        "<dir>".to_string()
    } else {
        Path::new(name).extension().map(|e| format!(".{}", e.to_string_lossy().to_lowercase())).unwrap_or_else(|| "<none>".into())
    };
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(v) = cache.lock().unwrap_or_else(|e| e.into_inner()).get(&ext) {
        return v.clone();
    }
    let probe = if dir { "folder".to_string() } else { format!("x{}", if ext.starts_with('.') { ext.as_str() } else { "" }) };
    let w = lbf_win::wide(&probe);
    let mut fi = SHFILEINFOW::default();
    let attr = if dir { FILE_ATTRIBUTE_DIRECTORY } else { FILE_ATTRIBUTE_NORMAL };
    // SAFETY: a file-attribute query (no disk access) into a local struct.
    unsafe {
        SHGetFileInfoW(
            PCWSTR(w.as_ptr()),
            attr,
            Some(&mut fi),
            std::mem::size_of::<SHFILEINFOW>() as u32,
            SHGFI_USEFILEATTRIBUTES | SHGFI_TYPENAME | SHGFI_SYSICONINDEX | SHGFI_SMALLICON,
        );
    }
    let v = (lbf_win::from_wide(&fi.szTypeName), fi.iIcon);
    cache.lock().unwrap_or_else(|e| e.into_inner()).insert(ext, v.clone());
    v
}

/// Files whose icon is their own (programs, shortcuts, icons): resolved per file, in the background.
pub fn has_own_icon(name: &str) -> bool {
    let n = name.to_lowercase();
    [".exe", ".lnk", ".ico", ".url", ".cur", ".ani", ".msc", ".appref-ms", ".scr", ".cpl"].iter().any(|e| n.ends_with(e))
}

/// The real icon of an item (slow for programs and shortcuts — call off the UI thread).
pub fn icon_of(abs: &Pidl) -> i32 {
    let mut fi = SHFILEINFOW::default();
    // SAFETY: SHGFI_PIDL with a valid absolute PIDL.
    unsafe {
        SHGetFileInfoW(
            PCWSTR(abs.as_ptr() as *const u16),
            FILE_FLAGS_AND_ATTRIBUTES(0),
            Some(&mut fi),
            std::mem::size_of::<SHFILEINFOW>() as u32,
            SHGFI_PIDL | SHGFI_SYSICONINDEX | SHGFI_SMALLICON,
        );
    }
    fi.iIcon
}

fn list_disk(dir: &Path, hidden: bool) -> Option<Vec<Entry>> {
    let pattern = lbf_win::wide::wide_path(&dir.join("*"));
    let mut d = WIN32_FIND_DATAW::default();
    let mut out = Vec::new();
    // SAFETY: FindFirstFileExW with a NUL-terminated pattern; the handle is closed below.
    unsafe {
        let h = FindFirstFileExW(PCWSTR(pattern.as_ptr()), FindExInfoBasic, &mut d as *mut _ as *mut _, FindExSearchNameMatch, None, FIND_FIRST_EX_LARGE_FETCH)
            .ok()?;
        loop {
            let name = lbf_win::from_wide(&d.cFileName);
            let a = d.dwFileAttributes;
            let is_hidden = a & FILE_ATTRIBUTE_HIDDEN.0 != 0;
            if name != "." && name != ".." && (hidden || !is_hidden) {
                let dir = a & FILE_ATTRIBUTE_DIRECTORY.0 != 0;
                let (kind, icon) = by_extension(&name, dir);
                out.push(Entry {
                    size: (!dir).then_some(((d.nFileSizeHigh as u64) << 32) | d.nFileSizeLow as u64),
                    mtime: ((d.ftLastWriteTime.dwHighDateTime as u64) << 32) | d.ftLastWriteTime.dwLowDateTime as u64,
                    ctime: ((d.ftCreationTime.dwHighDateTime as u64) << 32) | d.ftCreationTime.dwLowDateTime as u64,
                    attrs: a,
                    icon: if has_own_icon(&name) { -1 } else { icon },
                    kind,
                    dir,
                    hidden: is_hidden,
                    child: None,
                    full: None,
                    name,
                });
            }
            if FindNextFileW(h, &mut d).is_err() {
                break;
            }
        }
        let _ = FindClose(h);
    }
    Some(out)
}

fn strret(folder: &IShellFolder, child: *const ITEMIDLIST, flags: SHGDNF) -> String {
    let mut sr = STRRET::default();
    // SAFETY: STRRET filled by the folder and converted (and freed) by StrRetToStrW.
    unsafe {
        if folder.GetDisplayNameOf(child, flags, &mut sr).is_err() {
            return String::new();
        }
        let mut p = PWSTR::null();
        if StrRetToStrW(&mut sr, Some(child), &mut p).is_err() {
            return String::new();
        }
        take_pwstr(p)
    }
}

fn list_shell(at: &Pidl, hidden: bool) -> Option<Vec<Entry>> {
    use windows::Win32::Storage::EnhancedStorage::{PKEY_DateCreated, PKEY_DateModified, PKEY_ItemTypeText, PKEY_Size};
    use windows::Win32::System::Variant::{PSTF_UTC, VT_UI8, VariantToFileTime, VariantToUInt64};
    let folder = at.folder()?;
    let f2: Option<IShellFolder2> = windows::core::Interface::cast(&folder).ok();
    let mut flags = (SHCONTF_FOLDERS.0 | SHCONTF_NONFOLDERS.0) as u32;
    if hidden {
        flags |= SHCONTF_INCLUDEHIDDEN.0 as u32;
    }
    let mut out = Vec::new();
    // SAFETY: COM enumeration; each child PIDL is owned by a Child.
    unsafe {
        let mut en: Option<IEnumIDList> = None;
        let hr = folder.EnumObjects(HWND::default(), flags, &mut en);
        let en = if hr.is_ok() { en? } else { return Some(out) }; // e.g. an empty or unavailable drive
        loop {
            let mut ids = [std::ptr::null_mut(); 64];
            let mut got = 0u32;
            if en.Next(&mut ids, Some(&mut got)).is_err() || got == 0 {
                break;
            }
            for &raw in &ids[..got as usize] {
                let child = Child(raw);
                let mut attrs = SFGAO_FOLDER.0 | SFGAO_HIDDEN.0 | SFGAO_STREAM.0;
                let _ = folder.GetAttributesOf(&[child.as_ptr()], &mut attrs);
                // Zip files are folders *and* streams: list them as files, as Explorer does in details view.
                let dir = attrs & SFGAO_FOLDER.0 != 0 && attrs & SFGAO_STREAM.0 == 0;
                let name = strret(&folder, child.as_ptr(), SHGDN_INFOLDER);
                let mut e = Entry {
                    name,
                    dir,
                    hidden: attrs & SFGAO_HIDDEN.0 != 0,
                    size: None,
                    mtime: 0,
                    ctime: 0,
                    attrs: 0,
                    kind: String::new(),
                    icon: -1,
                    child: None,
                    full: None,
                };
                if let Some(f2) = &f2 {
                    if let Ok(v) = f2.GetDetailsEx(child.as_ptr(), &PKEY_Size)
                        && v.vt() == VT_UI8
                    {
                        e.size = VariantToUInt64(&v).ok();
                    }
                    if let Ok(v) = f2.GetDetailsEx(child.as_ptr(), &PKEY_DateModified)
                        && let Ok(ft) = VariantToFileTime(&v, PSTF_UTC)
                    {
                        e.mtime = ((ft.dwHighDateTime as u64) << 32) | ft.dwLowDateTime as u64;
                    }
                    if let Ok(v) = f2.GetDetailsEx(child.as_ptr(), &PKEY_DateCreated)
                        && let Ok(ft) = VariantToFileTime(&v, PSTF_UTC)
                    {
                        e.ctime = ((ft.dwHighDateTime as u64) << 32) | ft.dwLowDateTime as u64;
                    }
                    if let Ok(v) = f2.GetDetailsEx(child.as_ptr(), &PKEY_ItemTypeText) {
                        e.kind = v.to_string();
                    }
                }
                e.child = Some(child);
                out.push(e);
            }
        }
    }
    Some(out)
}

/// Lists a folder. `None` when it cannot be opened (gone, no access, drive not ready).
pub fn list(at: &Pidl, hidden: bool) -> Option<Listing> {
    // Disk folders (not zip files, which also have a path) take the fast path.
    if let Some(p) = at.fs_path().filter(|p| p.is_dir()) {
        return list_disk(&p, hidden).map(|entries| Listing { entries, on_disk: true });
    }
    list_shell(at, hidden).map(|entries| Listing { entries, on_disk: false })
}

/// Explorer's order: folders first, then names compared like Explorer does ("file2" before "file10").
pub fn explorer_cmp(a: &Entry, b: &Entry) -> std::cmp::Ordering {
    b.dir.cmp(&a.dir).then_with(|| {
        let (wa, wb) = (lbf_win::wide(&a.name), lbf_win::wide(&b.name));
        // SAFETY: two NUL-terminated strings.
        unsafe { StrCmpLogicalW(PCWSTR(wa.as_ptr()), PCWSTR(wb.as_ptr())) }.cmp(&0)
    })
}

/// The system image list for small icons (shared by the whole process; never destroyed).
pub fn system_image_list(large: bool) -> isize {
    // SHIL_LARGE = 0 (32 px), SHIL_SMALL = 1 (16 px)
    // SAFETY: plain query; the list belongs to the shell.
    unsafe {
        // The IImageList pointer *is* the HIMAGELIST of the system list; into_raw keeps it alive for the process.
        SHGetImageList::<windows::Win32::UI::Controls::IImageList>(if large { 0 } else { 1 })
            .map(|l| windows::core::Interface::into_raw(l) as isize)
            .unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_lists_and_navigates() {
        let _c = lbf_win::com::ComGuard::sta();
        let win = Pidl::parse(r"C:\Windows").unwrap();
        assert_eq!(win.fs_path().unwrap(), PathBuf::from(r"C:\Windows"));
        // Disk folder: same names as the standard library sees.
        let l = list(&win, true).unwrap();
        assert!(l.on_disk);
        let n = std::fs::read_dir(r"C:\Windows").unwrap().count();
        assert_eq!(l.entries.len(), n);
        assert!(l.entries.iter().any(|e| e.name.eq_ignore_ascii_case("System32") && e.dir));
        assert!(
            l.entries.iter().find(|e| e.name.eq_ignore_ascii_case("notepad.exe")).is_some_and(|e| e.size.unwrap_or(0) > 0 && e.mtime > 0 && !e.kind.is_empty())
        );
        // Ancestry for the breadcrumb: Desktop → This PC → C: → Windows.
        let chain: Vec<String> = win.ancestry().iter().map(Pidl::parsing_name).collect();
        assert_eq!(chain.len(), 4, "{chain:?}");
        assert!(chain[3].eq_ignore_ascii_case(r"C:\Windows"));
        // Virtual folders: This PC lists the C: drive; the Recycle Bin opens.
        let pc = Pidl::parse("shell:MyComputerFolder").unwrap();
        let drives = list(&pc, false).unwrap();
        assert!(!drives.on_disk);
        let c = drives.entries.iter().find(|e| e.name.contains("C:")).expect("C: in This PC");
        assert!(c.dir);
        let c_abs = pc.join(c.child.as_ref().unwrap());
        assert_eq!(c_abs.fs_path().unwrap(), PathBuf::from(r"C:\"));
        assert!(list(&Pidl::parse("shell:RecycleBinFolder").unwrap(), false).is_some());
        // Natural, folders-first order.
        let mk = |n: &str, d: bool| Entry {
            name: n.into(),
            dir: d,
            hidden: false,
            size: None,
            mtime: 0,
            ctime: 0,
            attrs: 0,
            kind: String::new(),
            icon: 0,
            child: None,
            full: None,
        };
        let mut v = [mk("file10.txt", false), mk("file2.txt", false), mk("zeta", true), mk("Alpha", true)];
        v.sort_by(explorer_cmp);
        assert_eq!(v.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["Alpha", "zeta", "file2.txt", "file10.txt"]);
        assert_eq!(Pidl::parse("shell:Downloads").unwrap(), Pidl::from_path(&PathBuf::from(std::env::var("USERPROFILE").unwrap()).join("Downloads")).unwrap());
    }
}

#[cfg(test)]
mod speed {
    /// `cargo test --release speed -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn listing_speed() {
        let _c = lbf_win::com::ComGuard::sta();
        for p in [r"C:\Windows\System32", r"C:\Windows\WinSxS", "shell:MyComputerFolder", "shell:RecycleBinFolder"] {
            let at = super::Pidl::parse(p).unwrap();
            let t = std::time::Instant::now();
            let mut l = super::list(&at, true).unwrap();
            let listed = t.elapsed();
            super::sort_entries(&mut l.entries, |a, b, n| b.dir.cmp(&a.dir).then(n));
            eprintln!("{p}: {} items listed in {listed:?}, sorted at {:?}", l.entries.len(), t.elapsed());
        }
    }
}

/// Sorts with a comparator that also gets each entry's name ready for `StrCmpLogicalW` (converted once, not per
/// comparison — 10× faster for folders with tens of thousands of items).
pub fn sort_entries(entries: &mut Vec<Entry>, mut cmp: impl FnMut(&Entry, &Entry, std::cmp::Ordering) -> std::cmp::Ordering) {
    let keys: Vec<Vec<u16>> = entries.iter().map(|e| lbf_win::wide(&e.name)).collect();
    let mut idx: Vec<usize> = (0..entries.len()).collect();
    idx.sort_by(|&a, &b| {
        // SAFETY: two NUL-terminated buffers.
        let by_name = unsafe { StrCmpLogicalW(PCWSTR(keys[a].as_ptr()), PCWSTR(keys[b].as_ptr())) }.cmp(&0);
        cmp(&entries[a], &entries[b], by_name)
    });
    let mut old: Vec<Option<Entry>> = std::mem::take(entries).into_iter().map(Some).collect();
    *entries = idx.into_iter().filter_map(|i| old[i].take()).collect();
}
