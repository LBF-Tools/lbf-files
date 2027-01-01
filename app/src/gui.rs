// SPDX-License-Identifier: MIT
//! The LBF Files window: navigation tree | one or two panes (each with tabs) | status. Folders are listed off the
//! UI thread into virtual lists, so even huge folders appear at once and never freeze the window.

use crate::cols::{self, Col};
use crate::fileops::{self, Op};
use crate::ops::{self, Choice, DropInfo, DropTarget, OURS};
use crate::shell::{self, Child, Entry, Listing, Pidl};
use crate::thumbs::{Done, Job, Pool, Target};
use lbf_core::{AppPaths, settings as cfg};
use lbf_i18n::{Arg, count, format_size, num, tr, tr_args};
use lbf_ui::dialogs::{self, Icon};
use lbf_ui::layout::Rect;
use lbf_ui::theme::TextColor;
use lbf_ui::tray;
use lbf_ui::window::{self, WindowSpec};
use lbf_ui::{Accel, Ctl, EditOpts, Flow, Handler, ListView, NMHDR, Win};
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetFocus, GetKeyState, SetFocus};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const ID_BACK: u16 = 100;
const ID_FWD: u16 = 101;
const ID_UP: u16 = 102;
const ID_REFRESH: u16 = 103;
const ID_ADDR: u16 = 104;
const ID_FILTER: u16 = 105;
const ID_MENU: u16 = 106;
const ID_TREE: u16 = 107;
const ID_STATUS: u16 = 108;
const ID_NEWTAB: u16 = 109;
const ID_CLOSETAB: u16 = 110;
const ID_LIST: u16 = 120; // + pane
const ID_CRUMB: u16 = 200; // … 239; 239 = "«" overflow
const ID_TAB: u16 = 300; // pane 0: 300…349, pane 1: 350…399
const CMD_ADDR: u16 = 400;
const CMD_FILTER: u16 = 401;
const CMD_NEXTTAB: u16 = 402;
const CMD_PREVTAB: u16 = 403;
const CMD_NEWFOLDER: u16 = 404;
const CMD_HIDDEN: u16 = 405;
const CMD_VIEW: u16 = 406; // … 408
const CMD_DUAL: u16 = 409;
const CMD_PANE: u16 = 410;
const CMD_PROPS: u16 = 411;
const MSG_LISTED: u32 = lbf_ui::WM_TOOL + 1;
const MSG_WORK: u32 = lbf_ui::WM_TOOL + 2;
const MSG_TREE: u32 = lbf_ui::WM_TOOL + 3;
const MSG_INIT: u32 = lbf_ui::WM_TOOL + 4;
const MSG_CHANGED: u32 = lbf_ui::WM_TOOL + 10; // + pane
const TIMER_REFRESH: usize = 1; // + pane
const TIMER_FILTER: usize = 3;
const TIMER_PREVIEW: usize = 20;
const CMD_PREVIEW: u16 = 412;
const CMD_SEARCH: u16 = 413;
const CMD_LBFCOPY: u16 = 414;
const ID_SEARCH_BTN: u16 = 415;
const CMD_REG_VERB: u16 = 416;
const CMD_REG_DEFAULT: u16 = 417;
const CMD_BOOKMARK: u16 = 418;
const CMD_SELECTALL: u16 = 419;
const CMD_BM: u16 = 430; // … 438: Ctrl+1…9
const M_BATCH: u16 = OURS + 11;
const M_COPY_TO: u16 = OURS + 12;
const M_MOVE_TO: u16 = OURS + 13;
const ID_PREV_INFO: u16 = 130;
const ID_PREV_TEXT: u16 = 131;
const ID_PREV_IMG: u16 = 132;
const ID_PREV_HOST: u16 = 133;
const MSG_SEARCH: u32 = lbf_ui::WM_TOOL + 5;
const MSG_SIZES: u32 = lbf_ui::WM_TOOL + 6;
/// Select the name without its extension: posted, because the list selects everything after telling us.
const MSG_EDIT_STEM: u32 = lbf_ui::WM_TOOL + 12;
const MSG_RENAMED: u32 = lbf_ui::WM_TOOL + 9;
const MSG_OPDONE: u32 = lbf_ui::WM_TOOL + 7;
const MSG_PREVIEW: u32 = lbf_ui::WM_TOOL + 8;
// Our own context-menu items.
const M_TAB: u16 = OURS + 1;
const M_COPY_OTHER: u16 = OURS + 2;
const M_MOVE_OTHER: u16 = OURS + 3;
const M_COPY_PATH: u16 = OURS + 4;
const M_ZIP: u16 = OURS + 5;
const M_7Z: u16 = OURS + 6;
const M_EXTRACT: u16 = OURS + 7;
const M_HASH: u16 = OURS + 8;
const M_RENAME_TOOL: u16 = OURS + 9;
const M_SHOW: u16 = OURS + 10;
/// Search results shown at most.
const MAX_RESULTS: usize = 5000;
const MAX_CRUMBS: usize = 39;

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
#[derive(Default)]
struct Settings {
    hidden: bool,
    /// 0 details, 1 list, 2 thumbnails
    view: u8,
    dual: bool,
    /// Open tabs of each pane (parsing names), restored at start.
    session: Vec<Vec<String>>,
    /// Visible columns in order ("name", "modified", …); empty = the defaults.
    columns: Vec<String>,
    /// Column widths at 96 DPI.
    widths: HashMap<String, i32>,
    /// Bookmarked folders (parsing names), in order.
    bookmarks: Vec<String>,
    /// The preview pane (Alt+P).
    preview: bool,
    /// Copies and moves go to LBF Copy (when installed).
    lbf_copy: bool,
}

struct Tab {
    at: Pidl,
    back: Vec<Pidl>,
    fwd: Vec<Pidl>,
}

struct Pane {
    tabs: Vec<Tab>,
    cur: usize,
    list: ListView,
    tab_btns: Vec<Ctl>,
    entries: Vec<Entry>,
    /// All entries in the order of the chosen column.
    order: Vec<usize>,
    /// The entries shown (filtered), in that order.
    rows: Vec<usize>,
    on_disk: bool,
    gen_: u64,
    loading: bool,
    notify: u32,
    sort: (Col, bool),
    /// The columns shown, in order.
    cols: Vec<Col>,
    filter: String,
    thumbs: HashMap<usize, i32>,
    asked: HashSet<usize>,
    drop: Rc<RefCell<DropInfo>>,
    /// Names to select once the listing arrives (refresh keeps the selection; "up" selects where we came from).
    select: Vec<String>,
    /// Start renaming the selected item once the listing arrives (a new folder).
    rename_new: bool,
    /// The folder `entries` belong to.
    shown: Option<Pidl>,
    /// The item whose name is being edited: the list can change meanwhile.
    editing: Option<Editing>,
    /// The query whose results are shown instead of the folder.
    search: Option<String>,
}

/// An item, independent of its row.
struct Editing {
    name: String,
    child: Option<Child>,
    full: Option<PathBuf>,
}

impl Pane {
    /// Empties the list. What is shown must always belong to the current folder: commands act on what is shown.
    fn empty(&mut self) {
        self.entries.clear();
        self.order.clear();
        self.rows.clear();
        clear_selection(self.list.0);
        self.list.set_item_count(0);
        let mut d = self.drop.borrow_mut();
        d.rows.clear();
        d.folder = Some(self.tabs[self.cur].at.clone());
    }

    fn tab(&self) -> &Tab {
        &self.tabs[self.cur]
    }
    fn at(&self) -> &Pidl {
        &self.tab().at
    }
}

struct App {
    paths: AppPaths,
    s: Settings,
    start: Vec<String>,
    panes: Vec<Pane>,
    focus: usize,
    tools: Vec<Ctl>,
    addr: Option<Ctl>,
    filter: Option<Ctl>,
    crumbs: Vec<(Ctl, Option<Pidl>)>,
    hidden_crumbs: Vec<Pidl>,
    addr_mode: bool,
    tree: Option<Ctl>,
    nodes: Vec<(Pidl, bool)>,
    status: Option<Ctl>,
    pool: Option<Pool>,
    thumb_list: isize,
    thumb_size: i32,
    /// The window is up and the first pane has been loaded.
    started: bool,
    prev: Vec<Ctl>,
    hosted: Option<lbf_shell::preview::Hosted>,
    prev_bitmap: isize,
    prev_gen: u64,
    /// Search through LBF Find (fast) or a folder walk.
    find_ok: bool,
    /// Tree items and node indexes of the bookmarks at the top of the tree.
    bm_items: Vec<isize>,
    bm_nodes: Vec<usize>,
}

pub fn run(paths: AppPaths, start: Vec<String>) {
    let s: Settings = cfg::load(&paths.settings_file());
    let app = App {
        paths,
        s,
        start,
        panes: vec![],
        focus: 0,
        tools: vec![],
        addr: None,
        filter: None,
        crumbs: vec![],
        hidden_crumbs: vec![],
        addr_mode: false,
        tree: None,
        nodes: vec![],
        status: None,
        pool: None,
        thumb_list: 0,
        thumb_size: 96,
        started: false,
        prev: vec![],
        hosted: None,
        prev_bitmap: 0,
        prev_gen: 0,
        find_ok: false,
        bm_items: vec![],
        bm_nodes: vec![],
    };
    let spec = WindowSpec {
        class: crate::WINDOW_CLASS.into(),
        title: tr("app-title"),
        width: 1100,
        height: 700,
        min_width: 640,
        min_height: 400,
        accept_files: false,
        main: true,
        popup: false,
    };
    if let Ok(w) = window::create(spec, Box::new(app)) {
        window::show(w);
        lbf_ui::run();
    }
}

fn send(h: HWND, msg: u32, w: usize, l: isize) -> isize {
    // SAFETY: messages to our own controls.
    unsafe { SendMessageW(h, msg, Some(WPARAM(w)), Some(LPARAM(l))).0 }
}

/// Local date and time of a FILETIME (Solar Hijri in Persian).
pub fn when(ft: u64) -> String {
    use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
    if ft == 0 {
        return String::new();
    }
    let f = FILETIME { dwLowDateTime: ft as u32, dwHighDateTime: (ft >> 32) as u32 };
    let (mut st, mut lt) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    // SAFETY: plain conversions.
    unsafe {
        let _ = windows::Win32::System::Time::FileTimeToSystemTime(&f, &mut st);
        let _ = windows::Win32::System::Time::SystemTimeToTzSpecificLocalTime(None, &st, &mut lt);
    }
    if lbf_i18n::lang() == "fa" {
        let j = lbf_calendar::jdn_to_jalali(lbf_calendar::gregorian_to_jdn(lbf_calendar::Date::new(lt.wYear as i64, lt.wMonth as u32, lt.wDay as u32)));
        num(format!("{}/{:02}/{:02} {:02}:{:02}", j.year, j.month, j.day, lt.wHour, lt.wMinute))
    } else {
        format!("{}-{:02}-{:02} {:02}:{:02}", lt.wYear, lt.wMonth, lt.wDay, lt.wHour, lt.wMinute)
    }
}

fn expand_env(s: &str) -> String {
    let w = lbf_win::wide(s);
    let mut buf = vec![0u16; 4096];
    // SAFETY: fixed buffer.
    let n = unsafe { windows::Win32::System::Environment::ExpandEnvironmentStringsW(windows::core::PCWSTR(w.as_ptr()), Some(&mut buf)) } as usize;
    if n == 0 || n > buf.len() { s.to_string() } else { String::from_utf16_lossy(&buf[..n - 1]) }
}

/// Explorer's ordering for a column (folders always first).
fn order(entries: &[Entry], (col, asc): (Col, bool)) -> Vec<usize> {
    let ext = |e: &Entry| {
        if e.dir { String::new() } else { std::path::Path::new(&e.name).extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default() }
    };
    shell::sorted(entries, |a, b, by_name| {
        let o = match col {
            Col::Modified => b.dir.cmp(&a.dir).then(a.mtime.cmp(&b.mtime)),
            Col::Created => b.dir.cmp(&a.dir).then(a.ctime.cmp(&b.ctime)),
            Col::Type => b.dir.cmp(&a.dir).then_with(|| a.kind.to_lowercase().cmp(&b.kind.to_lowercase())),
            Col::Size => b.dir.cmp(&a.dir).then(a.size.cmp(&b.size)),
            Col::Attributes => b.dir.cmp(&a.dir).then(cols::attr_letters(a.attrs).cmp(&cols::attr_letters(b.attrs))),
            Col::Extension => b.dir.cmp(&a.dir).then_with(|| ext(a).cmp(&ext(b))),
            Col::Folder => a.full.as_ref().and_then(|f| f.parent()).cmp(&b.full.as_ref().and_then(|f| f.parent())),
            Col::Name => std::cmp::Ordering::Equal,
        }
        .then_with(|| b.dir.cmp(&a.dir).then(by_name));
        if asc || a.dir != b.dir { o } else { o.reverse() }
    })
}

impl App {
    fn pane(&self) -> &Pane {
        &self.panes[self.focus]
    }

    fn save_settings(&mut self) {
        self.remember_columns(0);
        self.s.session = self.panes.iter().map(|p| p.tabs.iter().map(|t| t.at.parsing_name()).collect()).collect();
        let _ = cfg::save(&self.paths.settings_file(), &self.s);
    }

    fn new_pane(&mut self, w: Win, idx: usize, tabs: Vec<Pidl>) {
        let list = ListView::create_virtual(w, ID_LIST + idx as u16);
        // SAFETY: style and image lists of our own list view.
        unsafe {
            let st = GetWindowLongW(list.0, GWL_STYLE) as u32 | 0x200 /* LVS_EDITLABELS */;
            SetWindowLongW(list.0, GWL_STYLE, st as i32);
            send(list.0, LVM_SETIMAGELIST, LVSIL_SMALL as usize, shell::system_image_list(false));
            send(list.0, LVM_SETIMAGELIST, LVSIL_NORMAL as usize, self.thumb_list);
            let ex = LVS_EX_HEADERDRAGDROP;
            send(list.0, LVM_SETEXTENDEDLISTVIEWSTYLE, ex as usize, ex as isize);
        }
        let drop = Rc::new(RefCell::new(DropInfo { list: list.0, ..Default::default() }));
        // SAFETY: registering an OLE drop target on our own window (OLE is initialised in main).
        unsafe {
            let _ = windows::Win32::System::Ole::RegisterDragDrop(list.0, &DropTarget::create(Rc::clone(&drop)));
        }
        let tabs = tabs.into_iter().map(|at| Tab { at, back: vec![], fwd: vec![] }).collect();
        let p = Pane {
            tabs,
            cur: 0,
            list,
            tab_btns: vec![],
            entries: vec![],
            order: vec![],
            rows: vec![],
            on_disk: false,
            gen_: 0,
            loading: false,
            notify: 0,
            sort: (Col::Name, true),
            cols: vec![],
            filter: String::new(),
            thumbs: HashMap::new(),
            asked: HashSet::new(),
            drop,
            select: vec![],
            rename_new: false,
            shown: None,
            editing: None,
            search: None,
        };
        if idx < self.panes.len() {
            self.panes[idx] = p;
        } else {
            self.panes.push(p);
        }
        self.apply_columns(w, idx);
        self.apply_view(idx);
        self.rebuild_tabs(w, idx);
        // The very first listing starts once the window is up (MSG_INIT): the shell loads type handlers for it, and
        // that would compete with creating the window.
        if self.started || idx > 0 {
            self.load(w, idx);
        }
    }

    /// Builds the columns of pane `p` from settings (+ Folder for search results), with remembered widths.
    fn apply_columns(&mut self, w: Win, p: usize) {
        let mut v = cols::from_settings(&self.s.columns);
        if self.panes[p].search.is_some() {
            v.push(Col::Folder);
        }
        let spec: Vec<(String, i32, lbf_ui::listview::Align)> = v
            .iter()
            .map(|c| {
                let width = self.s.widths.get(c.key()).copied().unwrap_or_else(|| c.width());
                (tr(&c.title()), w.s(width), if c.right_aligned() { lbf_ui::listview::Align::End } else { lbf_ui::listview::Align::Start })
            })
            .collect();
        let pane = &mut self.panes[p];
        pane.list.set_columns(&spec);
        if !v.contains(&pane.sort.0) {
            pane.sort = (Col::Name, true);
        }
        pane.cols = v;
    }

    /// Reads widths and the dragged order of pane `p`'s columns back into settings.
    fn remember_columns(&mut self, p: usize) {
        let Some(pane) = self.panes.get(p) else { return };
        let n = pane.cols.len();
        if n == 0 {
            return;
        }
        // SAFETY: plain query.
        let dpi = unsafe { windows::Win32::UI::HiDpi::GetDpiForWindow(pane.list.0) }.max(96);
        let mut order = vec![0i32; n];
        send(pane.list.0, LVM_GETCOLUMNORDERARRAY, n, order.as_mut_ptr() as isize);
        let mut keys = Vec::new();
        for &i in &order {
            let Some(c) = pane.cols.get(i as usize) else { continue };
            let px = pane.list.column_width(i);
            self.s.widths.insert(c.key().to_string(), px * 96 / dpi as i32);
            if *c != Col::Folder {
                keys.push(c.key().to_string());
            }
        }
        // Name stays first (it carries the icon and the rename box).
        keys.retain(|k| k != "name");
        keys.insert(0, "name".into());
        self.s.columns = keys;
    }

    /// Right-click on the column headers: switch columns on and off.
    fn column_menu(&mut self, w: Win) {
        self.remember_columns(self.focus);
        let shown = cols::from_settings(&self.s.columns);
        let mut items: Vec<Option<(u16, String)>> = Col::OPTIONAL
            .iter()
            .enumerate()
            .map(|(i, c)| Some((900 + i as u16, format!("{}{}", if shown.contains(c) { "✓ " } else { "" }, tr(&c.title())))))
            .collect();
        items.push(None);
        items.push(Some((899, tr("columns-reset"))));
        let refs: Vec<tray::MenuItem> = items.iter().map(|i| i.as_ref().map(|(id, s)| (*id, s.as_str()))).collect();
        let Some(c) = tray::popup_menu(w.hwnd, &refs) else { return };
        if c == 899 {
            self.s.columns = Col::DEFAULT.iter().map(|c| c.key().to_string()).collect();
            self.s.widths.clear();
        } else if let Some(col) = Col::OPTIONAL.get((c - 900) as usize) {
            let mut v: Vec<String> = shown.iter().map(|c| c.key().to_string()).collect();
            if let Some(i) = v.iter().position(|k| k == col.key()) {
                v.remove(i);
            } else {
                v.push(col.key().to_string());
            }
            self.s.columns = v;
        }
        for p in 0..self.panes.len() {
            self.apply_columns(w, p);
            self.sort_and_filter(p, true);
        }
    }

    fn apply_view(&self, p: usize) {
        let list = self.panes[p].list.0;
        let style = [1u32 /* LVS_REPORT */, 3 /* LVS_LIST */, 0 /* LVS_ICON */][self.s.view.min(2) as usize];
        // SAFETY: switching the view style of our own list view.
        unsafe {
            let st = (GetWindowLongW(list, GWL_STYLE) as u32 & !3) | style;
            SetWindowLongW(list, GWL_STYLE, st as i32);
            let _ = windows::Win32::Graphics::Gdi::InvalidateRect(Some(list), None, true);
        }
    }

    /// Lists the current folder of pane `p` in the background.
    fn load(&mut self, w: Win, p: usize) {
        let pane = &mut self.panes[p];
        pane.gen_ += 1;
        let was_search = pane.search.take().is_some();
        if was_search {
            self.apply_columns(w, p);
        }
        let pane = &mut self.panes[p];
        pane.loading = true;
        pane.thumbs.clear();
        pane.asked.clear();
        if was_search || pane.shown.as_ref() != Some(pane.at()) {
            // Another folder: the old items must not stand under its name, not even for a moment.
            pane.empty();
            pane.shown = Some(pane.at().clone());
        }
        if self.panes.iter().all(|p| p.thumbs.is_empty()) {
            // Nothing refers to the old thumbnails any more (slot 0 is the blank one).
            // SAFETY: our own image list.
            unsafe {
                let _ = ImageList_SetImageCount(HIMAGELIST(self.thumb_list), 1);
            }
        }
        let pane = &mut self.panes[p];
        if let Some(pool) = &self.pool {
            pool.set_gen(p, pane.gen_);
        }
        let (at, g, hidden, h, sort) = (pane.at().clone(), pane.gen_, self.s.hidden, w.handle(), pane.sort);
        // Live updates for this folder (re-registered on every navigation).
        // SAFETY: change-notification registration for our window and a valid PIDL.
        unsafe {
            if pane.notify != 0 {
                let _ = SHChangeNotifyDeregister(pane.notify);
            }
            let entry = SHChangeNotifyEntry { pidl: at.as_ptr() as *mut _, fRecursive: false.into() };
            pane.notify = SHChangeNotifyRegister(
                w.hwnd,
                SHCNRF_ShellLevel | SHCNRF_InterruptLevel | SHCNRF_NewDelivery,
                SHCNE_ALLEVENTS.0 as i32,
                MSG_CHANGED + p as u32,
                1,
                &entry,
            );
        }
        std::thread::spawn(move || {
            let _com = lbf_win::com::ComGuard::sta();
            // Sorted here, so even 25,000-item folders do not hold up the window.
            let r = shell::list(&at, hidden).map(|l| {
                let o = order(&l.entries, sort);
                (l, o)
            });
            h.post(MSG_LISTED, (p, g, r));
        });
        self.after_navigation(w, p);
    }

    fn after_navigation(&mut self, w: Win, p: usize) {
        if p == self.focus {
            self.rebuild_crumbs(w);
            w.set_title(&format!("{} — {}", self.pane().at().display_name(), tr("app-title")));
            let t = self.pane().tab();
            self.tools[0].enable(!t.back.is_empty());
            self.tools[1].enable(!t.fwd.is_empty());
            self.tools[2].enable(!t.at.is_desktop());
        }
        let title = self.panes[p].at().display_name();
        if let Some(b) = self.panes[p].tab_btns.get(self.panes[p].cur) {
            b.set_text(&title);
        }
        self.update_status();
        let r = w.client_rect();
        self.layout(w, r);
    }

    fn navigate(&mut self, w: Win, p: usize, to: Pidl) {
        let pane = &mut self.panes[p];
        if *pane.at() == to {
            return;
        }
        let tab = &mut pane.tabs[pane.cur];
        let old = std::mem::replace(&mut tab.at, to);
        // Going up selects the folder we came from, as Explorer does.
        pane.select =
            if old.parent().is_some_and(|par| par == tab.at) { old.last_child().map(|_| vec![old.display_name()]).unwrap_or_default() } else { vec![] };
        tab.back.push(old);
        tab.fwd.clear();
        pane.filter.clear();
        if p == self.focus
            && let Some(f) = &self.filter
        {
            f.set_text("");
        }
        self.load(w, p);
    }

    fn history(&mut self, w: Win, forward: bool) {
        let p = self.focus;
        let pane = &mut self.panes[p];
        let tab = &mut pane.tabs[pane.cur];
        let Some(to) = (if forward { tab.fwd.pop() } else { tab.back.pop() }) else { return };
        let old = std::mem::replace(&mut tab.at, to);
        if forward {
            tab.back.push(old)
        } else {
            tab.fwd.push(old)
        }
        pane.select.clear();
        self.load(w, p);
    }

    fn up(&mut self, w: Win) {
        if let Some(parent) = self.pane().at().parent() {
            let p = self.focus;
            self.navigate(w, p, parent);
        }
    }

    // ---- rows ---------------------------------------------------------------------

    /// Re-sorts (column click) and re-filters; listings arrive already sorted from the background.
    fn sort_and_filter(&mut self, p: usize, resort: bool) {
        let pane = &mut self.panes[p];
        // The list keeps row numbers, which mean other items now: the selection goes with the items.
        let sel: HashSet<usize> = pane.list.selected().into_iter().filter_map(|r| pane.rows.get(r as usize).copied()).collect();
        clear_selection(pane.list.0);
        if resort {
            pane.order = order(&pane.entries, pane.sort);
        }
        let q = lbf_text::fold(&pane.filter);
        pane.rows = pane.order.iter().copied().filter(|&i| q.is_empty() || lbf_text::fold(&pane.entries[i].name).contains(&q)).collect();
        pane.list.set_item_count(pane.rows.len());
        if !sel.is_empty() {
            for (r, _) in pane.rows.iter().enumerate().filter(|(_, i)| sel.contains(i)) {
                let it = LVITEMW { stateMask: LVIS_SELECTED, state: LVIS_SELECTED, ..Default::default() };
                send(pane.list.0, LVM_SETITEMSTATE, r, &it as *const _ as isize);
            }
        }
        let mut d = pane.drop.borrow_mut();
        d.folder = Some(pane.at().clone());
        d.rows = pane.rows.iter().map(|&i| (pane.entries[i].name.clone(), pane.entries[i].dir)).collect();
    }

    fn abs(&self, p: usize, e: &Entry) -> Option<Pidl> {
        let pane = &self.panes[p];
        if let Some(f) = &e.full {
            return Pidl::from_path(f);
        }
        match (&e.child, pane.on_disk) {
            (Some(c), _) => Some(pane.at().join(c)),
            (None, true) => pane.at().fs_path().and_then(|d| Pidl::from_path(&d.join(&e.name))),
            _ => None,
        }
    }

    /// For background work: the item, or its path (resolved on the worker).
    fn target(&self, p: usize, e: &Entry) -> Option<Target> {
        let pane = &self.panes[p];
        if let Some(f) = &e.full {
            return Some(Target::Path(f.clone()));
        }
        match (&e.child, pane.on_disk) {
            (Some(c), _) => Some(Target::Item(pane.at().join(c))),
            (None, true) => pane.at().fs_path().map(|d| Target::Path(d.join(&e.name))),
            _ => None,
        }
    }

    fn selected(&self, p: usize) -> Vec<usize> {
        let pane = &self.panes[p];
        pane.list.selected().into_iter().filter_map(|r| pane.rows.get(r as usize).copied()).collect()
    }

    /// The folder the selection lives in, as a shell folder with the selected items in it. Search results can come
    /// from many folders: the menu then covers the items in the first one's folder.
    fn selection_context(&self, p: usize) -> Option<(IShellFolder, Vec<Child>, Pidl)> {
        let pane = &self.panes[p];
        if pane.search.is_some() {
            let sel = self.selected(p);
            let first = sel.first().and_then(|&i| pane.entries[i].full.clone())?;
            let dir = first.parent()?.to_path_buf();
            let at = Pidl::from_path(&dir)?;
            let folder = at.folder()?;
            let names: Vec<String> = sel
                .iter()
                .filter_map(|&i| pane.entries[i].full.as_ref())
                .filter(|f| f.parent() == Some(dir.as_path()))
                .filter_map(|f| f.file_name())
                .map(|n| n.to_string_lossy().into_owned())
                .collect();
            return Some((folder.clone(), ops::children(&folder, &names), at));
        }
        let at = pane.at().clone();
        let folder = at.folder()?;
        let items = self.selected_children(p, &folder);
        Some((folder, items, at))
    }

    /// Full paths of the selected disk items.
    fn selected_paths(&self, p: usize) -> Vec<PathBuf> {
        let pane = &self.panes[p];
        let dir = pane.at().fs_path();
        self.selected(p).iter().filter_map(|&i| pane.entries[i].full.clone().or_else(|| dir.as_ref().map(|d| d.join(&pane.entries[i].name)))).collect()
    }

    /// Relative IDs of the selected items (made from names for disk folders).
    fn selected_children(&self, p: usize, folder: &IShellFolder) -> Vec<Child> {
        let pane = &self.panes[p];
        let sel = self.selected(p);
        if pane.on_disk {
            let names: Vec<String> = sel.iter().map(|&i| pane.entries[i].name.clone()).collect();
            ops::children(folder, &names)
        } else {
            sel.iter().filter_map(|&i| pane.entries[i].child.clone()).collect()
        }
    }

    fn cell(&self, p: usize, row: usize, col: i32) -> String {
        let pane = &self.panes[p];
        let Some(e) = pane.rows.get(row).and_then(|&i| pane.entries.get(i)) else { return String::new() };
        match pane.cols.get(col as usize) {
            // (With direction marks in Persian; renaming works with the plain name, see `select_stem`.)
            Some(Col::Name) => lbf_i18n::ltr(&e.name),
            Some(Col::Modified) => when(e.mtime),
            Some(Col::Created) => when(e.ctime),
            Some(Col::Type) => e.kind.clone(),
            Some(Col::Size) => e.size.map(format_size).unwrap_or_default(),
            Some(Col::Attributes) => cols::attr_letters(e.attrs),
            Some(Col::Extension) => {
                if e.dir {
                    String::new()
                } else {
                    std::path::Path::new(&e.name).extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default()
                }
            }
            Some(Col::Folder) => e.full.as_ref().and_then(|f| f.parent()).map(|d| lbf_i18n::ltr(&d.display().to_string())).unwrap_or_default(),
            None => String::new(),
        }
    }

    fn update_status(&self) {
        let Some(st) = &self.status else { return };
        let pane = self.pane();
        if pane.loading && pane.entries.is_empty() {
            st.set_text(&tr("loading"));
            return;
        }
        let sel = self.selected(self.focus);
        let mut s = tr_args("items", &counted(pane.rows.len()));
        if !sel.is_empty() {
            let files: Vec<u64> = sel.iter().filter_map(|&i| pane.entries[i].size).collect();
            // A size only when files are selected (folders have none without scanning them).
            s = if files.is_empty() {
                format!("{s}   ·   {}", tr_args("selected-n", &[("count", Arg::Str(count(sel.len() as u64)))]))
            } else {
                format!(
                    "{s}   ·   {}",
                    tr_args("selected", &[("count", Arg::Str(count(sel.len() as u64))), ("size", Arg::from(format_size(files.iter().sum())))])
                )
            };
        }
        if !pane.filter.is_empty() {
            s = format!("{s}   ·   {}", tr_args("filtered", &[("total", Arg::Str(count(pane.entries.len() as u64)))]));
        }
        st.set_text(&s);
    }

    // ---- tabs, crumbs, tree ---------------------------------------------------------

    fn rebuild_tabs(&mut self, w: Win, p: usize) {
        for b in self.panes[p].tab_btns.drain(..) {
            b.destroy();
        }
        let titles: Vec<String> = self.panes[p].tabs.iter().map(|t| t.at.display_name()).collect();
        let cur = self.panes[p].cur;
        let btns: Vec<Ctl> = titles
            .iter()
            .enumerate()
            .take(50)
            .map(|(i, t)| {
                let b = Ctl::button(w, ID_TAB + (p * 50 + i) as u16, t);
                b.set_font_kind(w.dpi(), if i == cur { lbf_ui::font::FontKind::Bold } else { lbf_ui::font::FontKind::Normal });
                b
            })
            .collect();
        self.panes[p].tab_btns = btns;
        let r = w.client_rect();
        self.layout(w, r);
    }

    fn rebuild_crumbs(&mut self, w: Win) {
        for (c, _) in self.crumbs.drain(..) {
            c.destroy();
        }
        let chain = self.pane().at().ancestry();
        // The desktop root is implied (except when it is the place itself).
        let chain: Vec<Pidl> = if chain.len() > 1 { chain.into_iter().skip(1).collect() } else { chain };
        self.hidden_crumbs.clear();
        let mut list: Vec<(Ctl, Option<Pidl>)> = Vec::new();
        for (i, p) in chain.into_iter().enumerate().take(MAX_CRUMBS - 1) {
            let b = Ctl::button(w, ID_CRUMB + i as u16, &format!("{} ›", p.display_name()));
            list.push((b, Some(p)));
        }
        if let Some((last, Some(p))) = list.last() {
            last.set_text(&p.display_name());
            last.set_font_kind(w.dpi(), lbf_ui::font::FontKind::Bold);
        }
        self.crumbs = list;
        let r = w.client_rect();
        self.layout(w, r);
    }

    fn set_addr_mode(&mut self, w: Win, on: bool) {
        self.addr_mode = on;
        if let Some(a) = &self.addr {
            a.show(on);
            if on {
                a.set_text(&self.pane().at().editing_name());
                a.select_all();
                a.focus();
            }
        }
        for (c, _) in &self.crumbs {
            c.show(!on);
        }
        let r = w.client_rect();
        self.layout(w, r);
    }

    fn go_to_typed(&mut self, w: Win) {
        let Some(a) = &self.addr else { return };
        let text = expand_env(a.text().trim().trim_matches('"'));
        match Pidl::parse(&text) {
            Some(p) => {
                self.set_addr_mode(w, false);
                let is_file = p.fs_path().is_some_and(|f| f.is_file());
                if is_file {
                    ops::open(w.hwnd, &p);
                } else {
                    let f = self.focus;
                    self.navigate(w, f, p);
                    self.panes[f].list.ctl().focus();
                }
            }
            None => dialogs::message(Some(w.hwnd), &tr_args("not-found", &[("path", Arg::from(lbf_i18n::ltr(&text)))]), &tr("app-title"), Icon::Warning),
        }
    }

    fn tree_add(&mut self, parent: isize, p: Pidl, text: &str, icon: i32, children: bool) -> isize {
        self.tree_insert(parent, -0xFFFE, p, text, icon, children)
    }

    /// Inserts after `after` (TVI_FIRST = -0xFFFF, TVI_LAST = -0xFFFE, or an item).
    fn tree_insert(&mut self, parent: isize, after: isize, p: Pidl, text: &str, icon: i32, children: bool) -> isize {
        let Some(tree) = &self.tree else { return 0 };
        let mut t = lbf_win::wide(text);
        self.nodes.push((p, false));
        let ins = TVINSERTSTRUCTW {
            hParent: HTREEITEM(parent),
            hInsertAfter: HTREEITEM(after),
            Anonymous: TVINSERTSTRUCTW_0 {
                itemex: TVITEMEXW {
                    mask: TVIF_TEXT | TVIF_PARAM | TVIF_IMAGE | TVIF_SELECTEDIMAGE | TVIF_CHILDREN,
                    pszText: windows::core::PWSTR(t.as_mut_ptr()),
                    iImage: icon,
                    iSelectedImage: icon,
                    cChildren: TVITEMEXW_CHILDREN(children as i32),
                    lParam: LPARAM(self.nodes.len() as isize - 1),
                    ..Default::default()
                },
            },
        };
        send(tree.0, TVM_INSERTITEMW, 0, &ins as *const _ as isize)
    }

    /// The bookmarks section at the top of the tree (rebuilt when bookmarks change).
    fn fill_bookmarks(&mut self) {
        if let Some(t) = &self.tree {
            for h in self.bm_items.drain(..) {
                send(t.0, TVM_DELETEITEM, 0, h);
            }
        }
        self.bm_nodes.clear();
        let mut after = -0xFFFF; // TVI_FIRST
        for s in self.s.bookmarks.clone() {
            let Some(p) = Pidl::parse(&s) else { continue };
            let (name, icon) = (format!("★ {}", p.display_name()), shell::icon_of(&p));
            let h = self.tree_insert(0, after, p, &name, icon, true);
            self.bm_items.push(h);
            self.bm_nodes.push(self.nodes.len() - 1);
            after = h;
        }
    }

    fn toggle_bookmark(&mut self, at: &Pidl) {
        let key = at.parsing_name();
        match self.s.bookmarks.iter().position(|b| b.eq_ignore_ascii_case(&key)) {
            Some(i) => {
                self.s.bookmarks.remove(i);
            }
            None => self.s.bookmarks.push(key),
        }
        self.fill_bookmarks();
        self.save_settings();
    }

    fn fill_tree(&mut self, w: Win) {
        let places = [
            "shell:UsersFilesFolder",
            "shell:Desktop",
            "shell:Downloads",
            "shell:Personal",
            "shell:My Pictures",
            "shell:My Music",
            "shell:My Video",
            "shell:MyComputerFolder",
            "shell:NetworkPlacesFolder",
            "shell:RecycleBinFolder",
        ];
        for s in places {
            if let Some(p) = Pidl::parse(s) {
                let (name, icon) = (p.display_name(), shell::icon_of(&p));
                let pc = s == "shell:MyComputerFolder";
                let h = self.tree_add(0, p, &name, icon, s != "shell:RecycleBinFolder");
                if pc {
                    // This PC starts open, showing the drives. (Loaded directly: a TVM_EXPAND sent from here would notify
                    // a handler that is busy, and the load would never start.)
                    self.load_node(w, h, self.nodes.len() - 1);
                }
            }
        }
    }

    // ---- actions --------------------------------------------------------------------

    fn open_selection(&mut self, w: Win) {
        let p = self.focus;
        let sel = self.selected(p);
        let items: Vec<(bool, Option<Pidl>, String)> = sel
            .iter()
            .map(|&i| &self.panes[p].entries[i])
            .map(|e| (e.dir || e.name.to_lowercase().ends_with(".zip"), self.abs(p, e), e.name.clone()))
            .collect();
        if let [(true, Some(target), _)] = items.as_slice() {
            let t = target.clone();
            self.navigate(w, p, t);
            return;
        }
        // Opening dozens of programs is hardly ever meant (Explorer does not do it either).
        if items.len() > 15 && !dialogs::ask_yes_no(Some(w.hwnd), &tr_args("open-many", &[("count", Arg::Str(num(items.len())))]), &tr("app-title")) {
            return;
        }
        for (_, target, _) in items {
            if let Some(t) = target {
                ops::open(w.hwnd, &t);
            }
        }
    }

    fn verb(&mut self, w: Win, v: &str, background: bool) {
        let p = self.focus;
        let Some((folder, items, _)) =
            (if background { self.panes[p].at().folder().map(|f| (f, vec![], self.panes[p].at().clone())) } else { self.selection_context(p) })
        else {
            return;
        };
        if !background && items.is_empty() {
            return;
        }
        if let Err(e) = ops::verb(w.hwnd, &folder, &items, v)
            && e.code().0 != 0x800704C7u32 as i32
        // (cancelled by the user)
        {
            self.status_msg(&e.message());
        }
    }

    fn status_msg(&self, s: &str) {
        if let Some(st) = &self.status {
            st.set_text(s);
            st.set_color(Some(TextColor::Bad));
        }
    }

    fn context_menu(&mut self, w: Win, p: usize, at: Option<POINT>) {
        let Some((folder, items, _)) = (if self.selected(p).is_empty() {
            self.panes[p].at().folder().map(|f| (f, vec![], self.panes[p].at().clone()))
        } else {
            self.selection_context(p)
        }) else {
            return;
        };
        let extra = self.own_items(p);
        let pt = at.unwrap_or_else(|| {
            // From the keyboard: at the focused row (or the list's corner).
            let list = self.panes[p].list.0;
            let row = send(list, LVM_GETNEXTITEM, usize::MAX, LVNI_FOCUSED as isize);
            let mut r = RECT { left: LVIR_LABEL as i32, ..Default::default() };
            if row >= 0 {
                send(list, LVM_GETITEMRECT, row as usize, &mut r as *mut _ as isize);
            }
            let mut pt = POINT { x: r.left + 8, y: r.bottom };
            // SAFETY: plain conversion.
            unsafe {
                let _ = windows::Win32::Graphics::Gdi::ClientToScreen(list, &mut pt);
            }
            pt
        });
        // SAFETY: key state read.
        let extended = unsafe { GetKeyState(0x10) } < 0;
        match ops::context_menu(w.hwnd, &folder, &items, pt, extended, &extra) {
            Some(Choice::Rename) => self.rename_focused(p),
            Some(Choice::Ours(id)) => self.own_command(w, p, id),
            None => {}
        }
    }

    /// LBF Files' own context-menu items for the selection.
    fn own_items(&self, p: usize) -> Vec<(u16, String)> {
        let pane = &self.panes[p];
        let sel = self.selected(p);
        let mut v = Vec::new();
        if sel.is_empty() {
            return v;
        }
        let paths = self.selected_paths(p);
        if sel.len() == 1 && pane.entries[sel[0]].dir {
            v.push((M_TAB, tr("open-in-tab")));
        }
        if pane.search.is_some() {
            v.push((M_SHOW, tr("show-in-folder")));
        }
        if self.panes.len() > 1 && !paths.is_empty() && self.panes[1 - p].at().fs_path().is_some() {
            v.push((M_COPY_OTHER, tr("copy-to-other")));
            v.push((M_MOVE_OTHER, tr("move-to-other")));
        }
        if !paths.is_empty() {
            if paths.len() > 1 {
                v.push((M_BATCH, tr("batch-menu")));
            }
            v.push((M_COPY_TO, tr("copy-to")));
            v.push((M_MOVE_TO, tr("move-to")));
            v.push((M_COPY_PATH, tr("copy-path")));
            v.push((M_ZIP, tr("compress-zip")));
            v.push((M_7Z, tr("compress-7z")));
            if paths.len() == 1 && !pane.entries[sel[0]].dir && crate::tools::is_archive(&paths[0])
            /* (does not download it) */
            {
                v.push((M_EXTRACT, tr("extract-here")));
            }
            if paths.iter().zip(&sel).any(|(_, &i)| !pane.entries[i].dir) {
                v.push((M_HASH, tr("hashes")));
            }
            if fileops::tool("lbfrename.exe").is_some() {
                v.push((M_RENAME_TOOL, tr("rename-tool")));
            }
        }
        v
    }

    fn own_command(&mut self, w: Win, p: usize, id: u16) {
        let paths = self.selected_paths(p);
        let dir = self.panes[p].at().fs_path();
        match id {
            M_TAB => {
                if let Some(t) = self.selected(p).first().and_then(|&i| self.abs(p, &self.panes[p].entries[i])) {
                    let pane = &mut self.panes[p];
                    pane.tabs.push(Tab { at: t, back: vec![], fwd: vec![] });
                    self.rebuild_tabs(w, p);
                }
            }
            M_SHOW => {
                if let Some(f) = paths.first() {
                    let (folder, name) = (f.parent().and_then(Pidl::from_path), f.file_name().map(|n| n.to_string_lossy().into_owned()));
                    if let Some(folder) = folder {
                        self.navigate(w, p, folder);
                        self.panes[p].select = name.into_iter().collect();
                    }
                }
            }
            M_COPY_OTHER | M_MOVE_OTHER => {
                let dest = self.panes[1 - p].at().clone();
                self.file_op(w, if id == M_COPY_OTHER { Op::Copy } else { Op::Move }, Some(dest));
            }
            M_COPY_PATH => {
                let text = paths.iter().map(|p| format!("\"{}\"", p.display())).collect::<Vec<_>>().join("\r\n");
                if let Some(c) = lbf_win::clipboard::Opened::open(Some(w.hwnd)) {
                    c.empty();
                    c.set_text(&text);
                }
            }
            M_ZIP | M_7Z | M_EXTRACT | M_HASH => {
                let (h, dir) = (w.handle(), dir.clone().or_else(|| paths.first().and_then(|f| f.parent().map(PathBuf::from))));
                self.status_note(&tr("working"));
                std::thread::spawn(move || {
                    let r: Result<(String, Option<PathBuf>), String> = match id {
                        M_HASH => Ok((crate::tools::hashes(&paths), None)),
                        M_EXTRACT => crate::tools::extract_here(&paths[0]).map(|d| (String::new(), Some(d))),
                        _ => {
                            let fmt = if id == M_ZIP { lbf_archive::Format::Zip } else { lbf_archive::Format::SevenZ };
                            match dir {
                                Some(d) => crate::tools::compress(&paths, &d, fmt).map(|a| (String::new(), Some(a))),
                                None => Err("no folder".into()),
                            }
                        }
                    };
                    h.post(MSG_OPDONE, (id, r));
                });
            }
            M_BATCH => {
                let pane = &self.panes[p];
                let sel = self.selected(p);
                let items: Vec<(PathBuf, bool)> = paths.iter().cloned().zip(sel.iter().map(|&i| pane.entries[i].dir)).collect();
                let chosen: HashSet<usize> = sel.iter().copied().collect();
                // Names that stay as they are (a new name must not collide with them).
                let others: HashSet<String> = if pane.search.is_some() {
                    HashSet::new()
                } else {
                    pane.entries.iter().enumerate().filter(|(i, _)| !chosen.contains(i)).map(|(_, e)| e.name.to_lowercase()).collect()
                };
                if !items.is_empty() {
                    crate::batch_ui::open(items, others);
                }
            }
            M_COPY_TO | M_MOVE_TO => {
                if let Some(d) = dialogs::pick_folder(Some(w.hwnd), &tr(if id == M_COPY_TO { "copy-to" } else { "move-to" })).and_then(|d| Pidl::from_path(&d))
                {
                    self.file_op(w, if id == M_COPY_TO { Op::Copy } else { Op::Move }, Some(d));
                }
            }
            M_RENAME_TOOL => {
                if let Some(exe) = fileops::tool("lbfrename.exe") {
                    let args: Vec<String> = paths.iter().map(|p| p.display().to_string()).collect();
                    let _ = lbf_win::process::shell_execute(Some(w.hwnd), "open", &exe.display().to_string(), &args);
                }
            }
            _ => {}
        }
    }

    fn status_note(&self, s: &str) {
        if let Some(st) = &self.status {
            st.set_text(s);
            st.set_color(Some(TextColor::Muted));
        }
    }

    /// Copy/move/delete the selection on a worker thread (Windows shows its own progress and conflict dialogs).
    fn file_op(&mut self, w: Win, op: Op, dest: Option<Pidl>) {
        let p = self.focus;
        let paths = self.selected_paths(p);
        // LBF Copy takes copies and moves between disk folders when chosen.
        if self.s.lbf_copy
            && matches!(op, Op::Copy | Op::Move)
            && let (Some(exe), Some(d)) = (fileops::lbf_copy(), dest.as_ref().and_then(Pidl::fs_path))
            && !paths.is_empty()
        {
            fileops::with_lbf_copy(&exe, op, &paths, &d);
            return;
        }
        let pane = &self.panes[p];
        let items: Vec<Pidl> = self.selected(p).iter().filter_map(|&i| self.abs(p, &pane.entries[i])).collect();
        if items.is_empty() {
            return;
        }
        let (h, owner) = (w.handle(), w.hwnd.0 as isize);
        std::thread::spawn(move || {
            let _com = lbf_win::com::ComGuard::sta();
            let r = fileops::run(HWND(owner as *mut _), op, &items, dest.as_ref(), false).map_err(|e| e.message());
            h.post(MSG_OPDONE, (0u16, r.map(|_| (String::new(), None::<PathBuf>))));
        });
    }

    fn paste(&mut self, w: Win) {
        let p = self.focus;
        if self.panes[p].search.is_some() {
            return;
        }
        let dest = self.panes[p].at().clone();
        if self.s.lbf_copy
            && let (Some(exe), Some(d)) = (fileops::lbf_copy(), dest.fs_path())
        {
            let _ = lbf_win::process::shell_execute(Some(w.hwnd), "open", &exe.display().to_string(), &["paste".to_string(), d.display().to_string()]);
            return;
        }
        let (h, owner) = (w.handle(), w.hwnd.0 as isize);
        std::thread::spawn(move || {
            // The clipboard needs OLE on this thread.
            // SAFETY: paired OLE initialisation for this worker thread.
            unsafe {
                let _ = windows::Win32::System::Ole::OleInitialize(None);
            }
            let r = fileops::paste(HWND(owner as *mut _), &dest).map_err(|e| e.message());
            // SAFETY: see above.
            unsafe { windows::Win32::System::Ole::OleUninitialize() };
            h.post(MSG_OPDONE, (0u16, r.map(|_| (String::new(), None::<PathBuf>))));
        });
    }

    /// Searches the current folder and everything below it: LBF Find's index when it is running, else a walk.
    fn search(&mut self, w: Win, q: String) {
        let p = self.focus;
        let Some(root) = self.panes[p].at().fs_path() else {
            self.status_msg(&tr("search-disk-only"));
            return;
        };
        let pane = &mut self.panes[p];
        pane.gen_ += 1;
        pane.loading = true;
        let (g, h, hidden) = (pane.gen_, w.handle(), self.s.hidden);
        if let Some(pool) = &self.pool {
            pool.set_gen(p, g);
        }
        // A pending filter must not narrow the results that are about to arrive.
        w.kill_timer(TIMER_FILTER);
        self.status_note(&tr_args("searching", &[("query", Arg::from(q.clone()))]));
        std::thread::spawn(move || {
            let scope = root.display().to_string();
            let (entries, total, via_find, whole) = match lbf_ipc::find::search(&q, Some(&scope), MAX_RESULTS) {
                Some(r) => {
                    (r.hits.into_iter().map(|h| result_entry(PathBuf::from(h.p), h.d, (!h.d).then_some(h.s), h.m)).collect(), r.total, true, !r.building)
                }
                None => {
                    let (e, t, whole) = walk_search(&root, &q, hidden, MAX_RESULTS);
                    (e, t, false, whole)
                }
            };
            h.post(MSG_SEARCH, (p, g, q, entries, total, via_find, whole));
        });
    }

    /// Sizes of the listed folders, from LBF Find's index (only when it is running).
    fn request_sizes(&mut self, w: Win, p: usize) {
        let pane = &self.panes[p];
        if pane.search.is_some() || !pane.on_disk {
            return;
        }
        let Some(dir) = pane.at().fs_path() else { return };
        let dirs: Vec<(usize, String)> =
            pane.entries.iter().enumerate().filter(|(_, e)| e.dir).map(|(i, e)| (i, dir.join(&e.name).display().to_string())).collect();
        if dirs.is_empty() {
            return;
        }
        let (g, h) = (pane.gen_, w.handle());
        std::thread::spawn(move || {
            let paths: Vec<String> = dirs.iter().map(|d| d.1.clone()).collect();
            if let Some(sizes) = lbf_ipc::find::sizes(&paths) {
                let got: Vec<(usize, u64)> = dirs.iter().zip(sizes).filter_map(|((i, _), s)| s.map(|s| (*i, s))).collect();
                h.post(MSG_SIZES, (p, g, got));
            }
        });
    }

    /// Shows the single selected item in the preview pane.
    fn update_preview(&mut self, w: Win) {
        if !self.s.preview || self.prev.len() < 4 {
            return;
        }
        self.prev_gen += 1;
        self.hosted = None;
        for c in &self.prev[1..] {
            c.show(false);
        }
        let p = self.focus;
        let sel = self.selected(p);
        let [i] = sel.as_slice() else {
            self.prev[0].set_text(&if sel.is_empty() { String::new() } else { tr_args("selected-n", &[("count", Arg::Str(count(sel.len() as u64)))]) });
            return;
        };
        let e = &self.panes[p].entries[*i];
        let path = self.selected_paths(p).pop();
        let mut info = lbf_i18n::ltr(&e.name);
        if !e.kind.is_empty() {
            info = format!("{info}\r\n{}", e.kind);
        }
        if let Some(s) = e.size {
            info = format!("{info}  ·  {}", format_size(s));
        }
        if e.mtime > 0 {
            info = format!("{info}\r\n{}", when(e.mtime));
        }
        self.prev[0].set_text(&info);
        let (g, h) = (self.prev_gen, w.handle());
        match crate::preview::kind(path.as_deref(), e.dir) {
            crate::preview::Kind::Archive => {
                let Some(path) = path else { return };
                std::thread::spawn(move || {
                    if let Some(t) = crate::preview::archive_listing(&path) {
                        h.post(MSG_PREVIEW, (g, Some(t), 0isize));
                    }
                });
            }
            crate::preview::Kind::Text => {
                let Some(path) = path else { return };
                std::thread::spawn(move || {
                    if let Some(t) = crate::preview::text(&path) {
                        h.post(MSG_PREVIEW, (g, Some(t), 0isize));
                    }
                });
            }
            crate::preview::Kind::Handler(clsid) => {
                let host = &self.prev[3];
                host.show(true);
                let r = host.client_rect_of();
                if let Some(path) = path {
                    self.hosted = lbf_shell::preview::Hosted::open(&clsid, &path, host.0, RECT { left: 0, top: 0, right: r.0, bottom: r.1 });
                }
            }
            crate::preview::Kind::Thumbnail => {
                let Some(item) = self.target(p, e) else { return };
                let size = self.prev[2].client_rect_of();
                std::thread::spawn(move || {
                    let _com = lbf_win::com::ComGuard::sta();
                    let item = match item {
                        Target::Item(p) => Some(p),
                        Target::Path(p) => Pidl::from_path(&p),
                    };
                    if let Some(b) = item.and_then(|i| crate::thumbs::thumbnail(&i, size.0.min(size.1).max(64))) {
                        h.post(MSG_PREVIEW, (g, None::<String>, b));
                    }
                });
            }
        }
    }

    fn draw_preview(&self, dis: &DRAWITEMSTRUCT) {
        use windows::Win32::Graphics::Gdi::*;
        let pal = lbf_ui::theme::palette();
        // SAFETY: painting into the control's DC; GDI objects are released.
        unsafe {
            let b = CreateSolidBrush(pal.bg);
            FillRect(dis.hDC, &dis.rcItem, b);
            let _ = DeleteObject(HGDIOBJ(b.0));
            if self.prev_bitmap == 0 {
                return;
            }
            let bmp = HBITMAP(self.prev_bitmap as *mut _);
            let mut bm = BITMAP::default();
            GetObjectW(HGDIOBJ(bmp.0), std::mem::size_of::<BITMAP>() as i32, Some(&mut bm as *mut _ as *mut _));
            let src = CreateCompatibleDC(Some(dis.hDC));
            let old = SelectObject(src, HGDIOBJ(bmp.0));
            let (w, h) = (dis.rcItem.right - dis.rcItem.left, dis.rcItem.bottom - dis.rcItem.top);
            let (x, y) = ((w - bm.bmWidth) / 2, (h - bm.bmHeight.abs()) / 2);
            let blend = BLENDFUNCTION { BlendOp: 0, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: 1 };
            let _ = AlphaBlend(dis.hDC, x.max(0), y.max(0), bm.bmWidth, bm.bmHeight.abs(), src, 0, 0, bm.bmWidth, bm.bmHeight.abs(), blend);
            SelectObject(src, old);
            let _ = DeleteDC(src);
        }
    }

    /// Notes which item is being renamed.
    fn begin_edit(&mut self, p: usize, row: usize) {
        let pane = &mut self.panes[p];
        let e = pane.rows.get(row).and_then(|&i| pane.entries.get(i));
        pane.editing = e.map(|e| Editing { name: e.name.clone(), child: e.child.clone(), full: e.full.clone() });
    }

    /// Selects the name without its extension, as Explorer does.
    fn select_stem(&self, p: usize) {
        let Some(pane) = self.panes.get(p) else { return };
        let edit = send(pane.list.0, LVM_GETEDITCONTROL, 0, 0);
        let Some(name) = pane.editing.as_ref().map(|e| &e.name).filter(|_| edit != 0) else { return };
        let dir = pane.entries.iter().any(|e| e.dir && e.name == *name);
        let end = name.rfind('.').filter(|&d| d > 0 && !dir).map_or(-1, |d| name[..d].encode_utf16().count() as isize);
        let edit = Ctl(HWND(edit as *mut _));
        if edit.text() != *name {
            // The box starts with the text of the list, which has direction marks in Persian.
            edit.set_ltr();
            edit.set_text(name);
        }
        send(edit.0, EM_SETSEL, 0, end);
    }

    /// Starts renaming the focused item. Posted: the list asks for the name to put into the box, and that question does
    /// not reach us while a key or command is being handled (the box would open empty).
    fn rename_focused(&self, p: usize) {
        let list = self.panes[p].list.0;
        let row = send(list, LVM_GETNEXTITEM, usize::MAX, LVNI_FOCUSED as isize);
        if row >= 0 {
            let _ = list_focus(list);
            // SAFETY: a message to our own list view.
            unsafe {
                let _ = PostMessageW(Some(list), LVM_EDITLABELW, WPARAM(row as usize), LPARAM(0));
            }
        }
    }

    /// Renames the item whose name was edited. It is found by its own folder and name, never by its row.
    fn finish_rename(&mut self, w: Win, p: usize, e: Editing, new: &str) {
        if new.is_empty() || new == e.name {
            return;
        }
        if self.panes[p].on_disk {
            // In the background: questions about conflicts and slow network folders must not freeze the window.
            let dir = self.panes[p].shown.as_ref().and_then(Pidl::fs_path);
            let Some(old) = e.full.or_else(|| dir.map(|d| d.join(&e.name))) else { return };
            self.status_note(&tr("working"));
            let (h, owner, new) = (w.handle(), w.hwnd.0 as isize, new.to_string());
            std::thread::spawn(move || {
                let _com = lbf_win::com::ComGuard::sta();
                let r = fileops::rename_all(HWND(owner as *mut _), &[(old.clone(), new.clone())], false).map_err(|x| x.message());
                h.post(MSG_RENAMED, (p, old, new, r));
            });
            return;
        }
        // Phones, zip files…: only the shell folder itself can do it.
        let folder = self.panes[p].shown.as_ref().and_then(Pidl::folder);
        let (Some(folder), Some(k)) = (folder, e.child) else { return };
        match ops::rename(w.hwnd, &folder, &k, new, false) {
            Ok(()) => {
                self.panes[p].select = vec![new.to_string()];
                self.load(w, p);
            }
            Err(x) if x.code().0 != 0x800704C7u32 as i32 => dialogs::message(Some(w.hwnd), &x.message(), &tr("app-title"), Icon::Warning),
            Err(_) => {}
        }
    }

    fn renamed(&mut self, w: Win, p: usize, old: PathBuf, new: String, r: Result<bool, String>) {
        self.update_status();
        if let Err(e) = r {
            dialogs::message(Some(w.hwnd), &e, &tr("app-title"), Icon::Warning);
        }
        // Whether it was cancelled, or got another name because this one was taken, shows on the disk.
        let there = !old.exists() && old.with_file_name(&new).exists();
        let Some(pane) = self.panes.get_mut(p) else { return };
        if pane.search.is_some() {
            // Results stay; only this one gets its new name.
            if there && let Some(x) = pane.entries.iter_mut().find(|x| x.full.as_ref() == Some(&old)) {
                x.full = Some(old.with_file_name(&new));
                x.name = new;
            }
            pane.list.set_item_count(pane.rows.len());
        } else if pane.shown.as_ref().and_then(Pidl::fs_path).as_deref() == old.parent() {
            pane.select = vec![new];
            self.load(w, p);
        }
    }

    fn new_folder(&mut self, w: Win) {
        let p = self.focus;
        let Some(dir) = self.panes[p].at().fs_path() else { return };
        match ops::new_folder(&dir, &tr("new-folder")) {
            Some(name) => {
                // Select it and start renaming as soon as it appears.
                self.panes[p].select = vec![name];
                self.panes[p].rename_new = true;
                self.load(w, p);
            }
            None => self.status_msg(&tr("new-folder-failed")),
        }
    }

    fn set_dual(&mut self, w: Win, on: bool) {
        self.s.dual = on;
        if on && self.panes.len() < 2 {
            let at = self.pane().at().clone();
            let saved = self.s.session.get(1).cloned().unwrap_or_default();
            let tabs: Vec<Pidl> = saved.iter().filter_map(|s| Pidl::parse(s)).collect();
            self.new_pane(w, 1, if tabs.is_empty() { vec![at] } else { tabs });
        } else if !on && self.panes.len() > 1 {
            let p = self.panes.pop().expect("second pane");
            // SAFETY: tearing down our own controls and registrations.
            unsafe {
                let _ = windows::Win32::System::Ole::RevokeDragDrop(p.list.0);
                if p.notify != 0 {
                    let _ = SHChangeNotifyDeregister(p.notify);
                }
            }
            for b in &p.tab_btns {
                b.destroy();
            }
            p.list.ctl().destroy();
            self.focus = 0;
        }
        let r = w.client_rect();
        self.layout(w, r);
    }

    fn set_focus_pane(&mut self, w: Win, p: usize) {
        if p == self.focus || p >= self.panes.len() {
            return;
        }
        self.focus = p;
        if let Some(f) = &self.filter {
            f.set_text(&self.panes[p].filter.clone());
        }
        self.after_navigation(w, p);
    }

    fn menu(&mut self, w: Win) {
        let check = |b: bool, s: String| if b { format!("✓ {s}") } else { s };
        let v = self.s.view;
        let items = [
            Some((CMD_VIEW, check(v == 0, tr("view-details")))),
            Some((CMD_VIEW + 1, check(v == 1, tr("view-list")))),
            Some((CMD_VIEW + 2, check(v == 2, tr("view-thumbs")))),
            None,
            Some((CMD_HIDDEN, check(self.s.hidden, tr("show-hidden")))),
            Some((CMD_DUAL, check(self.s.dual, tr("dual-pane")))),
            None,
            Some((CMD_NEWFOLDER, tr("new-folder-menu"))),
            Some((ID_NEWTAB, tr("new-tab"))),
            Some((CMD_PREVIEW, check(self.s.preview, tr("preview-pane")))),
            Some((CMD_LBFCOPY, check(self.s.lbf_copy, tr("use-lbf-copy")))),
            None,
            Some((CMD_BOOKMARK, check(self.s.bookmarks.iter().any(|b| b.eq_ignore_ascii_case(&self.pane().at().parsing_name())), tr("bookmark-this")))),
            Some((CMD_REG_VERB, check(crate::register::has_verb(crate::register::CLASSES), tr("reg-verb")))),
            Some((CMD_REG_DEFAULT, check(crate::register::is_default(crate::register::CLASSES), tr("reg-default")))),
            None,
            Some((CMD_PROPS, tr("folder-properties"))),
        ];
        let refs: Vec<tray::MenuItem> = items.iter().map(|i| i.as_ref().map(|(id, s)| (*id, s.as_str()))).collect();
        if let Some(c) = tray::popup_menu(w.hwnd, &refs) {
            self.on_command(w, c, 0);
        }
    }

    fn handle_key(&mut self, w: Win, p: usize, vk: u16) {
        // SAFETY: key state read.
        let ctrl = unsafe { GetKeyState(0x11) } < 0;
        match (vk, ctrl) {
            (0x0D, _) => self.open_selection(w),
            (0x08, _) => self.history(w, false),
            (0x2E, _) => {
                // SAFETY: key state read.
                let shift = unsafe { GetKeyState(0x10) } < 0;
                self.file_op(w, if shift { Op::Delete } else { Op::Recycle }, None);
            }
            (0x71, _) => {
                if self.selected(p).len() > 1 {
                    self.own_command(w, p, M_BATCH);
                } else {
                    self.rename_focused(p);
                }
            }
            (0x43, true) => self.verb(w, "copy", false),
            (0x58, true) => self.verb(w, "cut", false),
            (0x56, true) => self.paste(w),
            _ => {}
        }
    }
}

/// A count for a text with a singular: `n` chooses the form, `count` is shown.
pub fn counted(n: usize) -> [(&'static str, Arg); 2] {
    [("n", Arg::from(n)), ("count", Arg::Str(count(n as u64)))]
}

/// A walk of `root` for names containing every word of `query` (used when LBF Find is not running).
fn walk_search(root: &std::path::Path, query: &str, hidden: bool, cap: usize) -> (Vec<Entry>, usize, bool) {
    let words: Vec<String> = query.split_whitespace().map(lbf_text::fold).collect();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    let mut out = Vec::new();
    let mut total = 0;
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        if std::time::Instant::now() > deadline {
            return (out, total, false);
        }
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for d in rd.flatten() {
            let name = d.file_name().to_string_lossy().into_owned();
            let Ok(md) = d.metadata() else { continue };
            use std::os::windows::fs::MetadataExt;
            let attrs = md.file_attributes();
            if !hidden && attrs & 2 != 0 {
                continue;
            }
            let is_dir = md.is_dir();
            // Not into junctions/symlinks (no loops), as Explorer's search.
            if is_dir && attrs & 0x400 == 0 {
                stack.push(d.path());
            }
            let folded = lbf_text::fold(&name);
            if words.iter().all(|w| folded.contains(w.as_str())) {
                total += 1;
                if out.len() < cap {
                    out.push(result_entry(d.path(), is_dir, if is_dir { None } else { Some(md.len()) }, md.last_write_time()));
                }
            }
        }
    }
    (out, total, true)
}

fn result_entry(path: PathBuf, dir: bool, size: Option<u64>, mtime: u64) -> Entry {
    // (Creation time and attributes are not in the index; they show for folder listings.)
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let (kind, icon) = shell::by_extension(&name, dir);
    Entry {
        icon: if shell::has_own_icon(&name) { -1 } else { icon },
        kind,
        name,
        dir,
        hidden: false,
        size,
        mtime,
        ctime: 0,
        attrs: 0,
        child: None,
        full: Some(path),
    }
}

/// A small window with text to read and copy (hash results).
struct TextWin {
    text: String,
    edit: Option<Ctl>,
    copy: Option<Ctl>,
}

fn show_text(title: &str, text: String) {
    let spec = WindowSpec {
        class: "LBF.Files.Text".into(),
        title: title.into(),
        width: 760,
        height: 380,
        min_width: 400,
        min_height: 200,
        accept_files: false,
        main: false,
        popup: false,
    };
    if let Ok(w) = window::create(spec, Box::new(TextWin { text, edit: None, copy: None })) {
        window::show(w);
    }
}

impl Handler for TextWin {
    fn on_create(&mut self, w: Win) {
        let e = Ctl::edit(w, 100, &self.text, EditOpts { multiline: true, readonly: true, mono: true });
        e.set_ltr();
        self.edit = Some(e);
        self.copy = Some(Ctl::button(w, 101, &tr("copy-all")));
        let r = w.client_rect();
        self.layout(w, r);
    }
    fn layout(&mut self, w: Win, client: Rect) {
        let mut f = Flow::new(client, w.dpi(), 10, 6);
        let lh = f.line_h();
        if let Some(e) = &self.edit {
            f.place_fill(e, client.h - lh - f.s(30));
        }
        f.newline();
        if let Some(c) = &self.copy {
            f.place_auto(c);
        }
    }
    fn on_command(&mut self, w: Win, id: u16, _code: u16) {
        if id == 101
            && let Some(c) = lbf_win::clipboard::Opened::open(Some(w.hwnd))
        {
            c.empty();
            c.set_text(&self.text);
        }
        if id == 2 {
            w.close();
        }
    }
}

fn clear_selection(list: HWND) {
    let it = LVITEMW { stateMask: LIST_VIEW_ITEM_STATE_FLAGS(LVIS_SELECTED.0 | LVIS_FOCUSED.0), ..Default::default() };
    send(list, LVM_SETITEMSTATE, usize::MAX, &it as *const _ as isize);
}

fn list_focus(h: HWND) -> bool {
    // SAFETY: focusing our own control.
    unsafe { SetFocus(Some(h)).is_ok() }
}

impl Handler for App {
    fn on_create(&mut self, w: Win) {
        let keys = ["◀", "▶", "▲", "⟳"];
        let tips = ["back", "forward", "up", "refresh"];
        self.tools = keys.iter().enumerate().map(|(i, k)| Ctl::button(w, ID_BACK + i as u16, k)).collect();
        let _ = tips;
        self.tools.push(Ctl::button(w, ID_MENU, "☰"));
        self.tools.push(Ctl::button(w, ID_NEWTAB, "+"));
        self.tools.push(Ctl::button(w, ID_CLOSETAB, "×"));
        self.tools.push(Ctl::button(w, ID_SEARCH_BTN, "🔍"));
        // The symbol buttons get real names (screen readers) and tooltips.
        let names = [
            ("◀", "tip-back"),
            ("▶", "tip-forward"),
            ("▲", "tip-up"),
            ("⟳", "tip-refresh"),
            ("☰", "tip-menu"),
            ("+", "tip-newtab"),
            ("×", "tip-closetab"),
            ("🔍", "tip-search"),
        ];
        let named: Vec<(HWND, &str, String)> = self.tools.iter().zip(names).map(|(c, (sym, k))| (c.0, sym, tr(k))).collect();
        lbf_ui::icons::name_and_tip(w.hwnd, &named, w.s(16));
        let addr = Ctl::edit(w, ID_ADDR, "", EditOpts::default());
        addr.set_ltr();
        addr.show(false);
        self.addr = Some(addr);
        let filter = Ctl::edit(w, ID_FILTER, "", EditOpts::default());
        filter.set_cue(&tr("filter-cue"));
        self.filter = Some(filter);
        let tree = Ctl::raw(w, "SysTreeView32", "", 0x1 | 0x4 | 0x20 | 0x200 | 0x1000 | 0x8000 | WS_TABSTOP.0, 0, ID_TREE);
        let pal = lbf_ui::theme::palette();
        // SAFETY: theming our own tree view.
        unsafe {
            let theme = if lbf_ui::theme::is_dark() { windows::core::w!("DarkMode_Explorer") } else { windows::core::w!("Explorer") };
            let _ = windows::Win32::UI::Controls::SetWindowTheme(tree.0, theme, windows::core::PCWSTR::null());
            send(tree.0, TVM_SETBKCOLOR, 0, pal.ctl_bg.0 as isize);
            send(tree.0, TVM_SETTEXTCOLOR, 0, pal.fg.0 as isize);
            send(tree.0, TVM_SETIMAGELIST, TVSIL_NORMAL as usize, shell::system_image_list(false));
            send(tree.0, TVM_SETEXTENDEDSTYLE, 0x4 /* TVS_EX_DOUBLEBUFFER */, 0x4);
        }
        self.tree = Some(tree);
        self.status = Some(Ctl::label(w, ID_STATUS, ""));
        // The preview pane: info, text, picture, and a host window for preview handlers.
        let info = Ctl::raw(w, "STATIC", "", 0x80 | 0x2000, 0, ID_PREV_INFO);
        let text = Ctl::edit(w, ID_PREV_TEXT, "", EditOpts { multiline: true, readonly: true, mono: true });
        let img = Ctl::raw(w, "STATIC", "", 0xD /* SS_OWNERDRAW */, 0, ID_PREV_IMG);
        let host = Ctl::raw(w, "STATIC", "", WS_CLIPCHILDREN.0, 0, ID_PREV_HOST);
        for c in [&info, &text, &img, &host] {
            c.show(false);
        }
        info.show(self.s.preview);
        self.prev = vec![info, text, img, host];
        self.thumb_size = w.s(96);
        // SAFETY: an image list we own for the thumbnails view (slot 0: blank placeholder).
        unsafe {
            let il = ImageList_Create(self.thumb_size, self.thumb_size, lbf_ui::picture::IMAGE_LIST, 64, 64);
            self.thumb_list = il.0 as isize;
        }
        lbf_ui::app::set_accelerators(
            w.hwnd,
            &[
                Accel { ctrl: false, shift: false, alt: true, key: 0x25, cmd: ID_BACK },
                Accel { ctrl: false, shift: false, alt: true, key: 0x27, cmd: ID_FWD },
                Accel { ctrl: false, shift: false, alt: true, key: 0x26, cmd: ID_UP },
                Accel { ctrl: false, shift: false, alt: false, key: 0x74, cmd: ID_REFRESH },
                Accel { ctrl: true, shift: false, alt: false, key: b'L' as u16, cmd: CMD_ADDR },
                Accel { ctrl: false, shift: false, alt: true, key: b'D' as u16, cmd: CMD_ADDR },
                Accel { ctrl: false, shift: false, alt: false, key: 0x73, cmd: CMD_ADDR },
                Accel { ctrl: true, shift: false, alt: false, key: b'F' as u16, cmd: CMD_FILTER },
                Accel { ctrl: false, shift: false, alt: false, key: 0x72, cmd: CMD_FILTER },
                Accel { ctrl: true, shift: false, alt: false, key: b'T' as u16, cmd: ID_NEWTAB },
                Accel { ctrl: true, shift: false, alt: false, key: b'W' as u16, cmd: ID_CLOSETAB },
                Accel { ctrl: true, shift: false, alt: false, key: 0x09, cmd: CMD_NEXTTAB },
                Accel { ctrl: true, shift: true, alt: false, key: 0x09, cmd: CMD_PREVTAB },
                Accel { ctrl: true, shift: true, alt: false, key: b'N' as u16, cmd: CMD_NEWFOLDER },
                Accel { ctrl: true, shift: false, alt: false, key: b'H' as u16, cmd: CMD_HIDDEN },
                Accel { ctrl: true, shift: true, alt: false, key: b'1' as u16, cmd: CMD_VIEW },
                Accel { ctrl: true, shift: true, alt: false, key: b'2' as u16, cmd: CMD_VIEW + 1 },
                Accel { ctrl: true, shift: true, alt: false, key: b'3' as u16, cmd: CMD_VIEW + 2 },
                Accel { ctrl: true, shift: false, alt: false, key: b'D' as u16, cmd: CMD_DUAL },
                Accel { ctrl: false, shift: false, alt: false, key: 0x75, cmd: CMD_PANE },
                Accel { ctrl: false, shift: false, alt: true, key: 0x0D, cmd: CMD_PROPS },
                Accel { ctrl: false, shift: false, alt: true, key: b'P' as u16, cmd: CMD_PREVIEW },
                Accel { ctrl: true, shift: false, alt: false, key: b'E' as u16, cmd: CMD_SEARCH },
                Accel { ctrl: true, shift: false, alt: false, key: b'B' as u16, cmd: CMD_BOOKMARK },
                Accel { ctrl: true, shift: false, alt: false, key: b'A' as u16, cmd: CMD_SELECTALL },
                Accel { ctrl: true, shift: false, alt: false, key: b'1' as u16, cmd: CMD_BM },
                Accel { ctrl: true, shift: false, alt: false, key: b'2' as u16, cmd: CMD_BM + 1 },
                Accel { ctrl: true, shift: false, alt: false, key: b'3' as u16, cmd: CMD_BM + 2 },
                Accel { ctrl: true, shift: false, alt: false, key: b'4' as u16, cmd: CMD_BM + 3 },
                Accel { ctrl: true, shift: false, alt: false, key: b'5' as u16, cmd: CMD_BM + 4 },
                Accel { ctrl: true, shift: false, alt: false, key: b'6' as u16, cmd: CMD_BM + 5 },
                Accel { ctrl: true, shift: false, alt: false, key: b'7' as u16, cmd: CMD_BM + 6 },
                Accel { ctrl: true, shift: false, alt: false, key: b'8' as u16, cmd: CMD_BM + 7 },
                Accel { ctrl: true, shift: false, alt: false, key: b'9' as u16, cmd: CMD_BM + 8 },
            ],
        );
        // The first folder is shown at once; the tree and the second pane follow right after.
        let start: Vec<Pidl> = if !self.start.is_empty() {
            self.start.iter().filter_map(|s| Pidl::parse(s)).collect()
        } else {
            self.s.session.first().map(|t| t.iter().filter_map(|s| Pidl::parse(s)).collect()).unwrap_or_default()
        };
        let start = if start.is_empty() { vec![Pidl::parse("shell:MyComputerFolder").unwrap_or_else(Pidl::desktop)] } else { start };
        self.pool = Some(Pool::new(2, w.handle(), MSG_WORK));
        self.new_pane(w, 0, start);
        w.handle().signal(MSG_INIT, 0);
    }

    fn layout(&mut self, w: Win, client: Rect) {
        if self.panes.is_empty() {
            return;
        }
        let mut f = Flow::new(client, w.dpi(), 8, 4);
        let lh = f.line_h();
        let bw = f.s(34);
        for t in &self.tools[..4] {
            f.place(t, bw, lh);
        }
        let fw = f.s(200);
        let crumbs_w = f.remaining() - fw - bw * 2 - f.gap * 3;
        let x0 = f.x;
        if self.addr_mode {
            if let Some(a) = &self.addr {
                f.place_edit(a, crumbs_w);
            }
        } else {
            // Crumbs from the right end backwards; the ones that do not fit are hidden.
            let widths: Vec<i32> = self.crumbs.iter().map(|(c, _)| c.preferred_width() + f.s(16)).collect();
            let mut used = 0;
            let mut first = self.crumbs.len();
            while first > 0 && used + widths[first - 1] + f.gap <= crumbs_w {
                first -= 1;
                used += widths[first] + f.gap;
            }
            for (i, (c, _)) in self.crumbs.iter().enumerate() {
                c.show(i >= first);
                if i >= first {
                    f.place(c, widths[i], lh);
                }
            }
            f.x = x0 + crumbs_w + f.gap;
        }
        if let Some(fl) = &self.filter {
            f.place_edit(fl, fw);
            f.place(&self.tools[7], bw, lh);
        }
        f.place(&self.tools[4], bw, lh);
        f.newline();
        let top = f.y;
        let bottom = client.h - lh - f.s(10);
        let tree_w = f.s(230);
        let prev_w = if self.s.preview { (client.w / 3).clamp(f.s(260), f.s(520)) } else { 0 };
        if self.s.preview && self.prev.len() == 4 {
            let px = client.w - f.s(8) - prev_w;
            let ih = lh * 3;
            self.prev[0].set_rect(Rect::new(px, top, prev_w, ih));
            let body = Rect::new(px, top + ih + f.gap, prev_w, bottom - top - ih - f.gap);
            for c in &self.prev[1..] {
                c.set_rect(body);
            }
            if let Some(h) = &self.hosted {
                h.set_rect(RECT { left: 0, top: 0, right: body.w, bottom: body.h });
            }
        }
        if let Some(t) = &self.tree {
            t.set_rect(Rect::new(f.s(8), top, tree_w, bottom - top));
        }
        let x = f.s(8) + tree_w + f.gap;
        let n = self.panes.len() as i32;
        let pw = (client.w - x - f.s(8) - f.gap * (n - 1) - if prev_w > 0 { prev_w + f.gap } else { 0 }) / n;
        for (i, p) in self.panes.iter().enumerate() {
            let px = x + i as i32 * (pw + f.gap);
            let mut tx = px;
            for b in &p.tab_btns {
                let bw2 = (b.preferred_width() + f.s(20)).min(f.s(180));
                b.set_rect(Rect::new(tx, top, bw2, lh));
                tx += bw2 + f.s(2);
            }
            if i == self.focus {
                self.tools[5].set_rect(Rect::new(tx, top, bw, lh));
                self.tools[6].set_rect(Rect::new(tx + bw + f.s(2), top, bw, lh));
                self.tools[6].show(p.tabs.len() > 1);
            }
            p.list.ctl().set_rect(Rect::new(px, top + lh + f.gap, pw, bottom - top - lh - f.gap));
        }
        if let Some(s) = &self.status {
            s.set_rect(Rect::new(f.s(8), bottom + f.s(4), client.w - f.s(16), lh));
        }
    }

    fn on_command(&mut self, w: Win, id: u16, code: u16) {
        let f = self.focus;
        match id {
            ID_BACK => self.history(w, false),
            ID_FWD => self.history(w, true),
            ID_UP => self.up(w),
            ID_REFRESH => {
                self.panes[f].select = self.selected(f).iter().map(|&i| self.panes[f].entries[i].name.clone()).collect();
                self.load(w, f);
            }
            ID_MENU => self.menu(w),
            ID_FILTER if code == EN_CHANGE as u16 => w.set_timer(TIMER_FILTER, 150),
            CMD_ADDR => self.set_addr_mode(w, true),
            CMD_FILTER => {
                if let Some(fl) = &self.filter {
                    fl.focus();
                    fl.select_all();
                }
            }
            // (Code 0. The box in which a name is edited has the number 1, too, and reports every letter.)
            1 if code == 0 => {
                // Enter: in the address box go there; in the filter jump to the list; in the list open.
                // SAFETY: focus query.
                let focus = unsafe { GetFocus() };
                if self.addr.as_ref().is_some_and(|a| a.0 == focus) {
                    self.go_to_typed(w);
                } else if self.filter.as_ref().is_some_and(|x| x.0 == focus) {
                    let q = self.filter.as_ref().map(|x| x.text()).unwrap_or_default();
                    if q.trim().is_empty() {
                        list_focus(self.panes[f].list.0);
                    } else {
                        self.search(w, q.trim().to_string());
                    }
                } else {
                    self.open_selection(w);
                }
            }
            2 => {
                if self.addr_mode {
                    self.set_addr_mode(w, false);
                    list_focus(self.panes[f].list.0);
                } else if self.panes[f].search.is_some() {
                    if let Some(fl) = &self.filter {
                        fl.set_text("");
                    }
                    self.load(w, f);
                } else if !self.panes[f].filter.is_empty()
                    && let Some(fl) = &self.filter
                {
                    fl.set_text("");
                }
            }
            ID_NEWTAB => {
                let at = self.panes[f].at().clone();
                let pane = &mut self.panes[f];
                pane.tabs.push(Tab { at, back: vec![], fwd: vec![] });
                pane.cur = pane.tabs.len() - 1;
                self.rebuild_tabs(w, f);
                self.load(w, f);
            }
            ID_CLOSETAB => {
                let pane = &mut self.panes[f];
                if pane.tabs.len() > 1 {
                    pane.tabs.remove(pane.cur);
                    pane.cur = pane.cur.min(pane.tabs.len() - 1);
                    self.rebuild_tabs(w, f);
                    self.load(w, f);
                }
            }
            CMD_NEXTTAB | CMD_PREVTAB => {
                let pane = &mut self.panes[f];
                let n = pane.tabs.len();
                pane.cur = if id == CMD_NEXTTAB { (pane.cur + 1) % n } else { (pane.cur + n - 1) % n };
                self.rebuild_tabs(w, f);
                self.load(w, f);
            }
            CMD_NEWFOLDER => self.new_folder(w),
            CMD_HIDDEN => {
                self.s.hidden = !self.s.hidden;
                for p in 0..self.panes.len() {
                    self.load(w, p);
                }
            }
            CMD_VIEW..=408 => {
                self.s.view = (id - CMD_VIEW) as u8;
                for p in 0..self.panes.len() {
                    self.apply_view(p);
                    self.panes[p].thumbs.clear();
                    self.panes[p].asked.clear();
                }
            }
            CMD_DUAL => self.set_dual(w, !self.s.dual),
            CMD_PANE => {
                let next = (f + 1) % self.panes.len();
                self.set_focus_pane(w, next);
                list_focus(self.panes[next].list.0);
            }
            CMD_PREVIEW => {
                self.s.preview = !self.s.preview;
                for c in &self.prev {
                    c.show(self.s.preview);
                }
                if !self.s.preview {
                    self.hosted = None;
                }
                let r = w.client_rect();
                self.layout(w, r);
                self.update_preview(w);
            }
            CMD_SEARCH => {
                if let Some(fl) = &self.filter {
                    fl.focus();
                    fl.select_all();
                }
            }
            CMD_LBFCOPY => self.s.lbf_copy = !self.s.lbf_copy,
            CMD_SELECTALL => {
                // In a text box: its text; elsewhere: every item.
                // SAFETY: focus query.
                let focus = unsafe { GetFocus() };
                if let Some(e) = [&self.addr, &self.filter].into_iter().flatten().find(|e| e.0 == focus) {
                    e.select_all();
                } else {
                    let it = LVITEMW { stateMask: LVIS_SELECTED, state: LVIS_SELECTED, ..Default::default() };
                    send(self.panes[f].list.0, LVM_SETITEMSTATE, usize::MAX, &it as *const _ as isize);
                    self.update_status();
                }
            }
            CMD_BOOKMARK => {
                let at = self.panes[f].at().clone();
                self.toggle_bookmark(&at);
            }
            CMD_BM..=438 => {
                if let Some(p) = self.s.bookmarks.get((id - CMD_BM) as usize).and_then(|s| Pidl::parse(s)) {
                    self.navigate(w, f, p);
                }
            }
            CMD_REG_VERB => {
                let base = crate::register::CLASSES;
                let r = if crate::register::has_verb(base) {
                    crate::register::remove_all(base)
                } else {
                    crate::register::add_verb(base, &lbf_win::process::current_exe(), &tr("open-in-files"))
                };
                if let Err(e) = r {
                    self.status_msg(&e.message());
                }
            }
            CMD_REG_DEFAULT => {
                let base = crate::register::CLASSES;
                if crate::register::is_default(base) {
                    let _ = crate::register::set_default(base, false);
                } else if dialogs::ask_yes_no(Some(w.hwnd), &tr("reg-default-ask"), &tr("app-title")) {
                    let exe = lbf_win::process::current_exe();
                    if let Err(e) = crate::register::add_verb(base, &exe, &tr("open-in-files")).and_then(|_| crate::register::set_default(base, true)) {
                        self.status_msg(&e.message());
                    }
                }
            }
            ID_SEARCH_BTN => {
                let q = self.filter.as_ref().map(|x| x.text()).unwrap_or_default();
                if !q.trim().is_empty() {
                    self.search(w, q.trim().to_string());
                }
            }
            id if id > OURS => self.own_command(w, f, id),
            CMD_PROPS => {
                let background = self.selected(f).is_empty();
                self.verb(w, "properties", background);
            }
            id if (ID_CRUMB..ID_CRUMB + MAX_CRUMBS as u16).contains(&id) => {
                if let Some((_, Some(p))) = self.crumbs.get((id - ID_CRUMB) as usize) {
                    let p = p.clone();
                    self.navigate(w, f, p);
                }
            }
            id if (ID_TAB..ID_TAB + 100).contains(&id) => {
                let (p, i) = (((id - ID_TAB) / 50) as usize, ((id - ID_TAB) % 50) as usize);
                if p < self.panes.len() {
                    self.set_focus_pane(w, p);
                    if self.panes[p].cur != i {
                        self.panes[p].cur = i;
                        self.rebuild_tabs(w, p);
                        self.load(w, p);
                    }
                }
            }
            _ => {}
        }
    }

    fn on_timer(&mut self, w: Win, id: usize) {
        w.kill_timer(id);
        match id {
            TIMER_FILTER => {
                let f = self.focus;
                let text = self.filter.as_ref().map(|x| x.text()).unwrap_or_default();
                if self.panes[f].search.as_deref() == Some(text.trim()) {
                    return; // the box just shows the query of the results
                }
                self.panes[f].filter = self.filter.as_ref().map(|x| x.text()).unwrap_or_default();
                self.sort_and_filter(f, false);
                self.update_status();
            }
            TIMER_PREVIEW => self.update_preview(w),
            id if (TIMER_REFRESH..TIMER_REFRESH + 2).contains(&id) => {
                let p = id - TIMER_REFRESH;
                // Search results stay put: a change in the folder must not replace them (F5 or Esc returns to it).
                if p < self.panes.len() && send(self.panes[p].list.0, LVM_GETEDITCONTROL, 0, 0) != 0 {
                    w.set_timer(id, 300); // not while a name is being typed
                } else if p < self.panes.len() && self.panes[p].search.is_none() {
                    self.panes[p].select = self.selected(p).iter().map(|&i| self.panes[p].entries[i].name.clone()).collect();
                    self.load(w, p);
                }
            }
            _ => {}
        }
    }

    fn on_notify(&mut self, w: Win, nm: &NMHDR, lparam: LPARAM) -> Option<LRESULT> {
        let id = nm.idFrom as u16;
        if id == ID_TREE {
            return self.tree_notify(w, nm, lparam);
        }
        if !(ID_LIST..ID_LIST + 2).contains(&id) {
            return None;
        }
        let p = (id - ID_LIST) as usize;
        if p >= self.panes.len() {
            return None;
        }
        match nm.code {
            LVN_GETDISPINFOW => {
                // SAFETY: LVN_GETDISPINFOW carries NMLVDISPINFOW.
                let di = unsafe { &mut *(lparam.0 as *mut NMLVDISPINFOW) };
                let row = di.item.iItem as usize;
                if di.item.mask.0 & LVIF_TEXT.0 != 0 && !di.item.pszText.is_null() && di.item.cchTextMax > 0 {
                    let s = self.cell(p, row, di.item.iSubItem);
                    let max = di.item.cchTextMax as usize - 1;
                    // SAFETY: writing at most cchTextMax units into the control's buffer.
                    unsafe {
                        let mut n = 0;
                        for u in s.encode_utf16().take(max) {
                            *di.item.pszText.0.add(n) = u;
                            n += 1;
                        }
                        *di.item.pszText.0.add(n) = 0;
                    }
                }
                if di.item.mask.0 & LVIF_IMAGE.0 != 0
                    && let Some(&i) = self.panes[p].rows.get(row)
                {
                    if self.s.view == 2 {
                        di.item.iImage = match self.panes[p].thumbs.get(&i) {
                            Some(&t) => t,
                            None => {
                                if self.panes[p].asked.insert(i)
                                    && let Some(t) = self.target(p, &self.panes[p].entries[i])
                                    && let Some(pool) = &self.pool
                                {
                                    pool.push(Job::Thumb { pane: p, generation: self.panes[p].gen_, idx: i, item: t, size: self.thumb_size });
                                }
                                -1
                            }
                        };
                    } else {
                        di.item.iImage = self.panes[p].entries[i].icon.max(0);
                    }
                }
                Some(LRESULT(0))
            }
            NM_CUSTOMDRAW => {
                // SAFETY: NM_CUSTOMDRAW from a list view carries NMLVCUSTOMDRAW.
                let cd = unsafe { &mut *(lparam.0 as *mut NMLVCUSTOMDRAW) };
                if cd.nmcd.dwDrawStage == CDDS_PREPAINT {
                    return Some(LRESULT(CDRF_NOTIFYITEMDRAW as isize));
                }
                if cd.nmcd.dwDrawStage == CDDS_ITEMPREPAINT {
                    // Hidden items look faded, as in Explorer.
                    let pane = &self.panes[p];
                    let hidden = pane.rows.get(cd.nmcd.dwItemSpec).is_some_and(|&i| pane.entries[i].hidden);
                    let pal = lbf_ui::theme::palette();
                    cd.clrText = if hidden { pal.muted } else { pal.fg };
                    return Some(LRESULT(CDRF_NEWFONT as isize));
                }
                Some(LRESULT(CDRF_DODEFAULT as isize))
            }
            LVN_ITEMCHANGED => {
                if self.s.preview {
                    w.set_timer(TIMER_PREVIEW, 150);
                }
                self.set_focus_pane(w, p);
                self.update_status();
                None
            }
            NM_SETFOCUS => {
                self.set_focus_pane(w, p);
                None
            }
            NM_DBLCLK => {
                self.set_focus_pane(w, p);
                self.open_selection(w);
                Some(LRESULT(0))
            }
            LVN_KEYDOWN => {
                // SAFETY: LVN_KEYDOWN carries NMLVKEYDOWN.
                let k = unsafe { &*(lparam.0 as *const NMLVKEYDOWN) };
                self.handle_key(w, p, k.wVKey);
                None
            }
            LVN_COLUMNCLICK => {
                // SAFETY: LVN_COLUMNCLICK carries NMLISTVIEW.
                let lv = unsafe { &*(lparam.0 as *const NMLISTVIEW) };
                let pane = &mut self.panes[p];
                let c = pane.cols.get(lv.iSubItem as usize).copied().unwrap_or(Col::Name);
                pane.sort = if pane.sort.0 == c { (c, !pane.sort.1) } else { (c, true) };
                self.sort_and_filter(p, true);
                None
            }
            LVN_BEGINDRAG | LVN_BEGINRDRAG => {
                if let Some((folder, items, _)) = self.selection_context(p) {
                    ops::drag(w.hwnd, &folder, &items);
                }
                None
            }
            LVN_BEGINLABELEDITW => {
                // SAFETY: NMLVDISPINFOW for the item being edited.
                let di = unsafe { &*(lparam.0 as *const NMLVDISPINFOW) };
                self.begin_edit(p, di.item.iItem as usize);
                w.handle().signal(MSG_EDIT_STEM, p);
                Some(LRESULT(0))
            }
            LVN_ENDLABELEDITW => {
                // SAFETY: NMLVDISPINFOW with the new text (null when cancelled).
                let di = unsafe { &*(lparam.0 as *const NMLVDISPINFOW) };
                if di.item.pszText.is_null() {
                    self.panes[p].editing = None;
                    return Some(LRESULT(0));
                }
                // SAFETY: NUL-terminated text from the control.
                let new = unsafe { di.item.pszText.to_string().unwrap_or_default() };
                if let Some(e) = self.panes[p].editing.take() {
                    // Invisible direction marks of our own must never get into a name.
                    let marks = |c: char| matches!(c, '\u{200E}' | '\u{202A}' | '\u{202C}');
                    let new: String = if e.name.contains(marks) { new } else { new.chars().filter(|c| !marks(*c)).collect() };
                    self.finish_rename(w, p, e, new.trim());
                }
                Some(LRESULT(0))
            }
            _ => None,
        }
    }

    fn on_message(&mut self, w: Win, msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
        if let Some(r) = ops::menu_message(msg, wparam, lparam) {
            return Some(r);
        }
        if msg == WM_ENDSESSION && wparam.0 != 0 && self.started {
            // Windows signs out or restarts and does not close windows first.
            self.save_settings();
        }
        if msg == WM_DRAWITEM {
            // SAFETY: WM_DRAWITEM carries a DRAWITEMSTRUCT.
            let dis = unsafe { &*(lparam.0 as *const DRAWITEMSTRUCT) };
            if dis.CtlID == ID_PREV_IMG as u32 {
                self.draw_preview(dis);
                return Some(LRESULT(1));
            }
        }
        if msg == WM_CONTEXTMENU {
            let from = HWND(wparam.0 as *mut _);
            if let Some(p) = self.panes.iter().position(|p| p.list.0 == from) {
                self.set_focus_pane(w, p);
                // On the column headers: choose the columns.
                if lparam.0 != -1 {
                    let pt = POINT { x: (lparam.0 & 0xFFFF) as i16 as i32, y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32 };
                    let header = HWND(send(from, LVM_GETHEADER, 0, 0) as *mut _);
                    let mut r = RECT::default();
                    // SAFETY: plain query.
                    unsafe {
                        let _ = GetWindowRect(header, &mut r);
                    }
                    if pt.y >= r.top && pt.y < r.bottom && pt.x >= r.left && pt.x < r.right {
                        self.column_menu(w);
                        return Some(LRESULT(0));
                    }
                }
                let at = (lparam.0 != -1).then_some(POINT { x: (lparam.0 & 0xFFFF) as i16 as i32, y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32 });
                self.context_menu(w, p, at);
                return Some(LRESULT(0));
            }
        }
        if (MSG_CHANGED..MSG_CHANGED + 2).contains(&msg) {
            // SAFETY: SHCNRF_NewDelivery hands us a locked notification that must be unlocked.
            unsafe {
                let mut pidls = std::ptr::null_mut();
                let mut event = 0i32;
                let lock =
                    SHChangeNotification_Lock(windows::Win32::Foundation::HANDLE(wparam.0 as *mut _), lparam.0 as u32, Some(&mut pidls), Some(&mut event));
                if !lock.is_invalid() {
                    let _ = SHChangeNotification_Unlock(lock);
                }
            }
            // Many changes arrive together (copying a folder): refresh once things settle.
            w.set_timer(TIMER_REFRESH + (msg - MSG_CHANGED) as usize, 300);
            return Some(LRESULT(0));
        }
        None
    }

    fn on_app(&mut self, w: Win, msg: u32, wparam: WPARAM, lparam: LPARAM) {
        match msg {
            MSG_INIT => {
                self.started = true;
                self.load(w, 0);
                self.fill_tree(w);
                self.fill_bookmarks();
                // Keep "Open in LBF Files" pointing at this copy if LBF Files moved.
                crate::register::follow_exe(crate::register::CLASSES, &lbf_win::process::current_exe(), &tr("open-in-files"));
                if self.s.dual {
                    self.set_dual(w, true);
                }
                // Remaining tabs of the session (the current one is already showing).
            }
            MSG_LISTED => {
                // SAFETY: posted with (usize, u64, Option<Listing>).
                let (p, g, r) = unsafe { lbf_ui::post::take::<(usize, u64, Option<(Listing, Vec<usize>)>)>(lparam) };
                if p >= self.panes.len() || self.panes[p].gen_ != g {
                    return;
                }
                if self.panes[p].shown.is_some() && !self.panes[p].entries.is_empty() && send(self.panes[p].list.0, LVM_GETEDITCONTROL, 0, 0) != 0 {
                    // A name is being typed: new contents would close the box and lose it. Refresh again afterwards.
                    self.panes[p].loading = false;
                    w.set_timer(TIMER_REFRESH + p, 300);
                    return;
                }
                let pane = &mut self.panes[p];
                pane.loading = false;
                match r {
                    Some((l, o)) => {
                        pane.entries = l.entries;
                        pane.order = o;
                        pane.on_disk = l.on_disk;
                    }
                    None => {
                        // Could not open it: go back where we were.
                        let name = pane.at().display_name();
                        pane.empty();
                        let tab = &mut pane.tabs[pane.cur];
                        if let Some(prev) = tab.back.pop() {
                            tab.at = prev;
                            self.load(w, p);
                        }
                        self.status_msg(&tr_args("cannot-open", &[("name", Arg::from(name))]));
                        return;
                    }
                }
                // A virtual list keeps selected row numbers across new contents: start clean.
                clear_selection(self.panes[p].list.0);
                self.sort_and_filter(p, false);
                // Select what should be selected (kept selection, or the folder we came up from).
                let pane = &self.panes[p];
                let want: HashSet<&str> = pane.select.iter().map(String::as_str).collect();
                let mut first = None;
                for (r, &i) in pane.rows.iter().enumerate() {
                    if want.contains(pane.entries[i].name.as_str()) || want.contains(pane.entries[i].name.to_lowercase().as_str()) {
                        let it = LVITEMW {
                            stateMask: LIST_VIEW_ITEM_STATE_FLAGS(LVIS_SELECTED.0 | LVIS_FOCUSED.0),
                            state: LIST_VIEW_ITEM_STATE_FLAGS(LVIS_SELECTED.0 | if first.is_none() { LVIS_FOCUSED.0 } else { 0 }),
                            ..Default::default()
                        };
                        send(pane.list.0, LVM_SETITEMSTATE, r, &it as *const _ as isize);
                        first.get_or_insert(r);
                    }
                }
                if let Some(r) = first {
                    send(pane.list.0, LVM_ENSUREVISIBLE, r, 0);
                } else if !pane.rows.is_empty() {
                    let it = LVITEMW { stateMask: LVIS_FOCUSED, state: LVIS_FOCUSED, ..Default::default() };
                    send(pane.list.0, LVM_SETITEMSTATE, 0, &it as *const _ as isize);
                }
                // Programs and shortcuts get their own icons in the background.
                if let Some(pool) = &self.pool {
                    let dir = self.panes[p].at().fs_path();
                    for (i, e) in self.panes[p].entries.iter().enumerate() {
                        if e.icon >= 0 {
                            continue;
                        }
                        let t = match (&e.child, &dir) {
                            (Some(c), _) => Some(Target::Item(self.panes[p].at().join(c))),
                            (None, Some(d)) => Some(Target::Path(d.join(&e.name))),
                            _ => None,
                        };
                        if let Some(t) = t {
                            pool.push(Job::Icon { pane: p, generation: g, idx: i, item: t });
                        }
                    }
                }
                self.panes[p].select.clear();
                if std::mem::take(&mut self.panes[p].rename_new) && first.is_some() {
                    self.rename_focused(p);
                }
                self.request_sizes(w, p);
                self.update_status();
                // SAFETY: repaint.
                unsafe {
                    let _ = windows::Win32::Graphics::Gdi::InvalidateRect(Some(self.panes[p].list.0), None, false);
                }
            }
            MSG_WORK => {
                // SAFETY: posted with thumbs::Done.
                let d = unsafe { lbf_ui::post::take::<Done>(lparam) };
                match d {
                    Done::Icon { pane, generation, idx, icon } => {
                        if let Some(pn) = self.panes.get_mut(pane).filter(|pn| pn.gen_ == generation) {
                            if let Some(e) = pn.entries.get_mut(idx) {
                                e.icon = icon;
                            }
                            if let Some(r) = pn.rows.iter().position(|&x| x == idx) {
                                send(pn.list.0, LVM_REDRAWITEMS, r, r as isize);
                            }
                        }
                    }
                    Done::Thumb { pane, generation, idx, bitmap } => {
                        let bmp = windows::Win32::Graphics::Gdi::HBITMAP(bitmap as *mut _);
                        if let Some(pn) = self.panes.get_mut(pane).filter(|pn| pn.gen_ == generation) {
                            // SAFETY: adding our bitmap to our image list, then releasing the bitmap.
                            let k = unsafe { ImageList_Add(HIMAGELIST(self.thumb_list), bmp, None) };
                            if k >= 0 {
                                pn.thumbs.insert(idx, k);
                                if let Some(r) = pn.rows.iter().position(|&x| x == idx) {
                                    send(pn.list.0, LVM_REDRAWITEMS, r, r as isize);
                                }
                            }
                        }
                        // SAFETY: the bitmap was handed to us.
                        unsafe {
                            let _ = windows::Win32::Graphics::Gdi::DeleteObject(windows::Win32::Graphics::Gdi::HGDIOBJ(bmp.0));
                        }
                    }
                }
            }
            MSG_SEARCH => {
                // SAFETY: posted with (usize, u64, String, Vec<Entry>, usize, bool).
                let (p, g, q, entries, total, via_find, whole) = unsafe { lbf_ui::post::take::<(usize, u64, String, Vec<Entry>, usize, bool, bool)>(lparam) };
                if p >= self.panes.len() || self.panes[p].gen_ != g {
                    return;
                }
                self.find_ok = via_find;
                let pane = &mut self.panes[p];
                pane.loading = false;
                pane.empty();
                pane.entries = entries;
                pane.on_disk = true;
                pane.search = Some(q.clone());
                pane.filter.clear();
                clear_selection(pane.list.0);
                self.apply_columns(w, p);
                self.sort_and_filter(p, true);
                if let Some(pool) = &self.pool {
                    for (i, e) in self.panes[p].entries.iter().enumerate() {
                        if e.icon < 0
                            && let Some(f) = &e.full
                        {
                            pool.push(Job::Icon { pane: p, generation: g, idx: i, item: Target::Path(f.clone()) });
                        }
                    }
                }
                let shown = self.panes[p].rows.len();
                let mut s = {
                    let [n, shown] = counted(total);
                    tr_args("results", &[n, shown, ("query", Arg::from(lbf_i18n::ltr(&q)))])
                };
                if total > shown {
                    s = format!("{s} · {}", tr_args("results-shown", &[("shown", Arg::Str(count(shown as u64)))]));
                }
                s = format!("{s} · {}", tr(if via_find { "via-find" } else { "via-walk" }));
                if !whole {
                    s = format!("{s} · {}", tr("results-partial"));
                }
                self.status_note(&s);
            }
            MSG_SIZES => {
                // SAFETY: posted with (usize, u64, Vec<(usize, u64)>).
                let (p, g, got) = unsafe { lbf_ui::post::take::<(usize, u64, Vec<(usize, u64)>)>(lparam) };
                if let Some(pane) = self.panes.get_mut(p).filter(|pn| pn.gen_ == g) {
                    for (i, s) in got {
                        if let Some(e) = pane.entries.get_mut(i) {
                            e.size = Some(s);
                        }
                    }
                    // SAFETY: repaint.
                    unsafe {
                        let _ = windows::Win32::Graphics::Gdi::InvalidateRect(Some(pane.list.0), None, false);
                    }
                }
            }
            MSG_EDIT_STEM => self.select_stem(wparam.0),
            MSG_RENAMED => {
                // SAFETY: posted with (usize, PathBuf, String, Result<bool, String>).
                let (p, old, new, r) = unsafe { lbf_ui::post::take::<(usize, PathBuf, String, Result<bool, String>)>(lparam) };
                self.renamed(w, p, old, new, r);
            }
            MSG_OPDONE => {
                // SAFETY: posted with (u16, Result<(String, Option<PathBuf>), String>).
                let (id, r) = unsafe { lbf_ui::post::take::<(u16, Result<(String, Option<PathBuf>), String>)>(lparam) };
                match r {
                    Ok((text, made)) => {
                        if id == M_HASH {
                            show_text(&tr("hashes"), text);
                        }
                        // Select what was made (archive or extracted folder) once it appears.
                        let f = self.focus;
                        if let Some(n) = made.as_ref().and_then(|m| m.file_name()) {
                            self.panes[f].select = vec![n.to_string_lossy().into_owned()];
                            self.load(w, f);
                        }
                        self.update_status();
                    }
                    Err(e) => self.status_msg(&e),
                }
            }
            MSG_PREVIEW => {
                // SAFETY: posted with (u64, Option<String>, isize).
                let (g, text, bmp) = unsafe { lbf_ui::post::take::<(u64, Option<String>, isize)>(lparam) };
                if g != self.prev_gen || self.prev.len() < 4 {
                    if bmp != 0 {
                        // SAFETY: a bitmap nobody else owns.
                        unsafe {
                            let _ = windows::Win32::Graphics::Gdi::DeleteObject(windows::Win32::Graphics::Gdi::HGDIOBJ(bmp as *mut _));
                        }
                    }
                    return;
                }
                if let Some(t) = text {
                    self.prev[1].set_text(&t);
                    self.prev[1].show(true);
                } else if bmp != 0 {
                    if self.prev_bitmap != 0 {
                        // SAFETY: replacing our previous bitmap.
                        unsafe {
                            let _ = windows::Win32::Graphics::Gdi::DeleteObject(windows::Win32::Graphics::Gdi::HGDIOBJ(self.prev_bitmap as *mut _));
                        }
                    }
                    self.prev_bitmap = bmp;
                    self.prev[2].show(true);
                    // SAFETY: repaint.
                    unsafe {
                        let _ = windows::Win32::Graphics::Gdi::InvalidateRect(Some(self.prev[2].0), None, true);
                    }
                }
            }
            MSG_TREE => {
                // SAFETY: posted with (isize, usize, Vec<(String, Pidl, i32)>).
                let (item, node, kids) = unsafe { lbf_ui::post::take::<(isize, usize, Vec<(String, Pidl, i32)>)>(lparam) };
                if let Some(n) = self.nodes.get_mut(node) {
                    n.1 = true;
                }
                if kids.is_empty()
                    && let Some(t) = &self.tree
                {
                    let it = TVITEMEXW { mask: TVIF_CHILDREN, hItem: HTREEITEM(item), cChildren: TVITEMEXW_CHILDREN(0), ..Default::default() };
                    send(t.0, TVM_SETITEMW, 0, &it as *const _ as isize);
                }
                for (name, p, icon) in kids {
                    self.tree_add(item, p, &name, icon, true);
                }
                if let Some(t) = &self.tree {
                    send(t.0, TVM_EXPAND, TVE_EXPAND.0 as usize, item);
                }
            }
            _ => {}
        }
    }

    fn on_close(&mut self, _w: Win) -> bool {
        self.save_settings();
        for p in &self.panes {
            // SAFETY: undoing our registrations.
            unsafe {
                let _ = windows::Win32::System::Ole::RevokeDragDrop(p.list.0);
                if p.notify != 0 {
                    let _ = SHChangeNotifyDeregister(p.notify);
                }
            }
        }
        true
    }
}

impl App {
    fn tree_notify(&mut self, w: Win, nm: &NMHDR, lparam: LPARAM) -> Option<LRESULT> {
        match nm.code {
            TVN_ITEMEXPANDINGW => {
                // SAFETY: TVN_ITEMEXPANDINGW carries NMTREEVIEWW.
                let tv = unsafe { &*(lparam.0 as *const NMTREEVIEWW) };
                let node = tv.itemNew.lParam.0 as usize;
                if tv.action == TVE_EXPAND && self.nodes.get(node).is_some_and(|n| !n.1) {
                    self.load_node(w, tv.itemNew.hItem.0, node);
                    return Some(LRESULT(1)); // expanded when the children arrive
                }
                None
            }
            NM_RCLICK => {
                let tree = self.tree.as_ref()?.0;
                let (cx, cy) = window::cursor_pos();
                let mut pt = POINT { x: cx, y: cy };
                // SAFETY: plain conversion and hit test on our own tree.
                unsafe {
                    let _ = windows::Win32::Graphics::Gdi::ScreenToClient(tree, &mut pt);
                }
                let mut hit = TVHITTESTINFO { pt, ..Default::default() };
                let item = send(tree, TVM_HITTEST, 0, &mut hit as *mut _ as isize);
                if item == 0 {
                    return None;
                }
                let mut it = TVITEMEXW { mask: TVIF_PARAM, hItem: HTREEITEM(item), ..Default::default() };
                send(tree, TVM_GETITEMW, 0, &mut it as *mut _ as isize);
                let node = it.lParam.0 as usize;
                let p = self.nodes.get(node).map(|n| n.0.clone())?;
                let is_bm = self.bm_nodes.contains(&node);
                let items = [Some((1u16, tr("open-in-tab"))), Some((2u16, tr(if is_bm { "bookmark-remove" } else { "bookmark-add" })))];
                let refs: Vec<tray::MenuItem> = items.iter().map(|i| i.as_ref().map(|(id, s)| (*id, s.as_str()))).collect();
                match tray::popup_menu(w.hwnd, &refs) {
                    Some(1) => {
                        let f = self.focus;
                        self.panes[f].tabs.push(Tab { at: p, back: vec![], fwd: vec![] });
                        self.rebuild_tabs(w, f);
                    }
                    Some(2) => self.toggle_bookmark(&p),
                    _ => {}
                }
                Some(LRESULT(1))
            }
            TVN_SELCHANGEDW => {
                // SAFETY: TVN_SELCHANGEDW carries NMTREEVIEWW.
                let tv = unsafe { &*(lparam.0 as *const NMTREEVIEWW) };
                if let Some((p, _)) = self.nodes.get(tv.itemNew.lParam.0 as usize) {
                    let p = p.clone();
                    let f = self.focus;
                    self.navigate(w, f, p);
                }
                None
            }
            _ => None,
        }
    }

    /// Lists a tree node's subfolders in the background (network folders can be slow); MSG_TREE inserts them.
    fn load_node(&mut self, w: Win, item: isize, node: usize) {
        let Some((p, _)) = self.nodes.get(node) else { return };
        let (p, h, hidden) = (p.clone(), w.handle(), self.s.hidden);
        if let Some(n) = self.nodes.get_mut(node) {
            n.1 = true;
        }
        {
            {
                {
                    std::thread::spawn(move || {
                        let _com = lbf_win::com::ComGuard::sta();
                        let mut kids: Vec<(String, Pidl, i32)> = Vec::new();
                        if let Some(l) = shell::list(&p, hidden) {
                            let mut dirs: Vec<Entry> = l.entries.into_iter().filter(|e| e.dir).collect();
                            dirs.sort_by(shell::explorer_cmp);
                            for e in dirs.iter().take(2000) {
                                let abs = match (&e.child, l.on_disk) {
                                    (Some(c), _) => Some(p.join(c)),
                                    (None, true) => p.fs_path().and_then(|d| Pidl::from_path(&d.join(&e.name))),
                                    _ => None,
                                };
                                if let Some(a) = abs {
                                    // Drives and special folders have their own icons; plain folders share one.
                                    let icon = if l.on_disk { e.icon } else { shell::icon_of(&a) };
                                    kids.push((e.name.clone(), a, icon));
                                }
                            }
                        }
                        h.post(MSG_TREE, (item, node, kids));
                    });
                }
            }
        }
    }
}

/// Client size of a control (width, height).
trait ClientSize {
    fn client_rect_of(&self) -> (i32, i32);
}

impl ClientSize for Ctl {
    fn client_rect_of(&self) -> (i32, i32) {
        let mut r = RECT::default();
        // SAFETY: plain query on our own control.
        unsafe {
            let _ = GetClientRect(self.0, &mut r);
        }
        (r.right - r.left, r.bottom - r.top)
    }
}
