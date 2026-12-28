// SPDX-License-Identifier: MIT
//! The batch-rename window.

use crate::batch::{self, Case, Rules};
use crate::shell::Pidl;
use lbf_i18n::{Arg, num, tr, tr_args};
use lbf_ui::layout::Rect;
use lbf_ui::theme::TextColor;
use lbf_ui::window::{self, WindowSpec};
use lbf_ui::{Ctl, EditOpts, Flow, Handler, ListView, NMHDR, Win};
use std::collections::HashSet;
use std::path::PathBuf;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Controls::{LVN_GETDISPINFOW, NM_CUSTOMDRAW};
use windows::Win32::UI::WindowsAndMessaging::EN_CHANGE;

const ID_FIND: u16 = 100;
const ID_REPLACE: u16 = 101;
const ID_PREFIX: u16 = 102;
const ID_SUFFIX: u16 = 103;
const ID_START: u16 = 104;
const ID_CASE: u16 = 105;
const ID_EXT: u16 = 106;
const ID_LIST: u16 = 107;
const ID_STATUS: u16 = 108;
const ID_LBL: u16 = 120;
const ID_GO: u16 = 1;
const MSG_DONE: u32 = lbf_ui::WM_TOOL + 1;

struct BatchWin {
    items: Vec<(PathBuf, bool)>,
    /// Names in the folder that are not being renamed (lower-case).
    others: HashSet<String>,
    rules: Rules,
    news: Vec<String>,
    bad: Vec<Option<&'static str>>,
    fields: Vec<Ctl>,
    labels: Vec<Ctl>,
    list: Option<ListView>,
    status: Option<Ctl>,
    busy: bool,
}

/// Opens the window for `items` (full paths, is-folder); `others` = the other names in their folder.
pub fn open(items: Vec<(PathBuf, bool)>, others: HashSet<String>) {
    let spec = WindowSpec {
        class: "LBF.Files.Batch".into(),
        title: tr_args("batch-title", &[("count", Arg::Str(num(items.len())))]),
        width: 760,
        height: 560,
        min_width: 520,
        min_height: 380,
        accept_files: false,
        main: false,
        popup: false,
    };
    let w = BatchWin {
        items,
        others,
        rules: Rules { start: 1, ..Default::default() },
        news: vec![],
        bad: vec![],
        fields: vec![],
        labels: vec![],
        list: None,
        status: None,
        busy: false,
    };
    if let Ok(win) = window::create(spec, Box::new(w)) {
        window::show(win);
    }
}

fn case_label(c: Case) -> String {
    tr(match c {
        Case::Keep => "case-keep",
        Case::Lower => "case-lower",
        Case::Upper => "case-upper",
        Case::Title => "case-title",
    })
}

impl BatchWin {
    fn f(&self, id: u16) -> &Ctl {
        self.fields.iter().find(|c| c.id() == id).expect("field")
    }

    fn recompute(&mut self) {
        if self.fields.is_empty() {
            return;
        }
        self.rules.find = self.f(ID_FIND).text();
        self.rules.replace = self.f(ID_REPLACE).text();
        self.rules.prefix = self.f(ID_PREFIX).text();
        self.rules.suffix = self.f(ID_SUFFIX).text();
        let start: String = self.f(ID_START).text().chars().map(|c| lbf_text::digits::ascii_digit(c).unwrap_or(c)).collect();
        self.rules.start = start.trim().parse().unwrap_or(1);
        self.rules.with_ext = self.f(ID_EXT).checked();
        let names: Vec<(String, bool)> =
            self.items.iter().map(|(p, d)| (p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), *d)).collect();
        self.news = batch::preview(&names, &self.rules);
        // A name is taken by an untouched item or by an earlier new name.
        let mut taken = self.others.clone();
        self.bad = self
            .news
            .iter()
            .zip(&names)
            .map(|(n, (old, _))| {
                let p = if n == old { None } else { batch::problem(n, &taken) };
                taken.insert(n.trim().to_lowercase());
                p
            })
            .collect();
        let changed = self.news.iter().zip(&names).filter(|(n, (o, _))| n != &o).count();
        let problems = self.bad.iter().filter(|b| b.is_some()).count();
        if let Some(l) = &self.list {
            l.set_item_count(self.news.len());
            // SAFETY: repaint.
            unsafe {
                let _ = windows::Win32::Graphics::Gdi::InvalidateRect(Some(l.0), None, false);
            }
        }
        if let Some(s) = &self.status {
            if problems > 0 {
                s.set_text(&tr_args("batch-problems", &[("count", Arg::Str(num(problems)))]));
                s.set_color(Some(TextColor::Bad));
            } else {
                s.set_text(&tr_args("batch-ready", &[("count", Arg::Str(num(changed)))]));
                s.set_color(Some(TextColor::Muted));
            }
        }
        if let Some(go) = self.fields.iter().find(|c| c.id() == ID_GO) {
            go.enable(problems == 0 && changed > 0 && !self.busy);
        }
    }
}

impl Handler for BatchWin {
    fn on_create(&mut self, w: Win) {
        let keys = ["batch-find", "batch-replace", "batch-prefix", "batch-suffix", "batch-start"];
        self.labels = keys.iter().enumerate().map(|(i, k)| Ctl::label(w, ID_LBL + i as u16, &tr(k))).collect();
        let e = |id: u16, t: &str| Ctl::edit(w, id, t, EditOpts::default());
        self.fields = vec![
            e(ID_FIND, ""),
            e(ID_REPLACE, ""),
            e(ID_PREFIX, ""),
            e(ID_SUFFIX, ""),
            e(ID_START, "1"),
            Ctl::button(w, ID_CASE, &format!("{} ▾", case_label(Case::Keep))),
            Ctl::checkbox(w, ID_EXT, &tr("batch-ext"), false),
            Ctl::default_button(w, ID_GO, &tr("batch-go")),
        ];
        self.f(ID_PREFIX).set_cue(&tr("batch-number-hint"));
        let list = ListView::create_virtual(w, ID_LIST);
        list.set_columns(&[(tr("batch-old"), w.s(320), lbf_ui::listview::Align::Start), (tr("batch-new"), w.s(320), lbf_ui::listview::Align::Start)]);
        self.list = Some(list);
        self.status = Some(Ctl::label(w, ID_STATUS, ""));
        self.recompute();
        let r = w.client_rect();
        self.layout(w, r);
    }

    fn layout(&mut self, w: Win, client: Rect) {
        if self.fields.is_empty() {
            return;
        }
        let mut f = Flow::new(client, w.dpi(), 12, 6);
        let lh = f.line_h();
        let lw = f.s(110);
        let half = (f.remaining() - lw * 2 - f.gap * 3) / 2;
        for (row, (a, b)) in [(ID_FIND, ID_REPLACE), (ID_PREFIX, ID_SUFFIX)].into_iter().enumerate() {
            f.place(&self.labels[row * 2], lw, lh);
            f.place_edit(self.f(a), half);
            f.place(&self.labels[row * 2 + 1], lw, lh);
            f.place_edit(self.f(b), half);
            f.newline();
        }
        f.place(&self.labels[4], lw, lh);
        f.place_edit(self.f(ID_START), f.s(70));
        f.place_auto(self.f(ID_CASE));
        f.place_auto(self.f(ID_EXT));
        f.newline();
        if let Some(l) = &self.list {
            f.place_fill(&l.ctl(), client.h - f.y - lh * 2 - f.s(30));
        }
        f.newline();
        f.place_auto(self.f(ID_GO));
        if let Some(s) = &self.status {
            f.place_fill(s, lh);
        }
    }

    fn on_command(&mut self, w: Win, id: u16, code: u16) {
        match id {
            ID_FIND | ID_REPLACE | ID_PREFIX | ID_SUFFIX | ID_START if code == EN_CHANGE as u16 => self.recompute(),
            ID_EXT => self.recompute(),
            ID_CASE => {
                self.rules.case = match self.rules.case {
                    Case::Keep => Case::Lower,
                    Case::Lower => Case::Upper,
                    Case::Upper => Case::Title,
                    Case::Title => Case::Keep,
                };
                self.f(ID_CASE).set_text(&format!("{} ▾", case_label(self.rules.case)));
                self.recompute();
            }
            ID_GO if !self.busy => {
                let pairs: Vec<(PathBuf, String)> = self
                    .items
                    .iter()
                    .zip(&self.news)
                    .filter(|((p, _), n)| p.file_name().map(|o| o.to_string_lossy() != n.as_str()).unwrap_or(false))
                    .map(|((p, _), n)| (p.clone(), n.trim().to_string()))
                    .collect();
                self.busy = true;
                self.recompute();
                let (h, owner) = (w.handle(), w.hwnd.0 as isize);
                std::thread::spawn(move || {
                    let _com = lbf_win::com::ComGuard::sta();
                    let items: Vec<(Pidl, String)> = pairs.into_iter().filter_map(|(p, n)| Pidl::from_path(&p).map(|x| (x, n))).collect();
                    let r = crate::fileops::rename_all(HWND(owner as *mut _), &items, false).map_err(|e| e.message());
                    h.post(MSG_DONE, r);
                });
            }
            2 => w.close(),
            _ => {}
        }
    }

    fn on_notify(&mut self, _w: Win, nm: &NMHDR, lparam: LPARAM) -> Option<LRESULT> {
        if nm.idFrom != ID_LIST as usize {
            return None;
        }
        match nm.code {
            LVN_GETDISPINFOW => {
                ListView::fill_dispinfo(lparam, |r, c| match c {
                    0 => self.items.get(r).and_then(|(p, _)| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
                    _ => match self.bad.get(r).copied().flatten() {
                        Some(k) => format!("{}   ⚠ {}", self.news.get(r).cloned().unwrap_or_default(), tr(k)),
                        None => self.news.get(r).cloned().unwrap_or_default(),
                    },
                });
                Some(LRESULT(0))
            }
            NM_CUSTOMDRAW => {
                use windows::Win32::UI::Controls::*;
                // SAFETY: NM_CUSTOMDRAW from a list view carries NMLVCUSTOMDRAW.
                let cd = unsafe { &mut *(lparam.0 as *mut NMLVCUSTOMDRAW) };
                if cd.nmcd.dwDrawStage == CDDS_PREPAINT {
                    return Some(LRESULT(CDRF_NOTIFYITEMDRAW as isize));
                }
                if cd.nmcd.dwDrawStage == CDDS_ITEMPREPAINT {
                    let bad = self.bad.get(cd.nmcd.dwItemSpec).is_some_and(|b| b.is_some());
                    let pal = lbf_ui::theme::palette();
                    cd.clrText = if bad { pal.bad } else { pal.fg };
                    return Some(LRESULT(CDRF_NEWFONT as isize));
                }
                Some(LRESULT(CDRF_DODEFAULT as isize))
            }
            _ => None,
        }
    }

    fn on_app(&mut self, w: Win, msg: u32, _wparam: WPARAM, lparam: LPARAM) {
        if msg == MSG_DONE {
            // SAFETY: posted with Result<bool, String>.
            let r = unsafe { lbf_ui::post::take::<Result<bool, String>>(lparam) };
            self.busy = false;
            match r {
                Ok(_) => w.close(),
                Err(e) => {
                    if let Some(s) = &self.status {
                        s.set_text(&e);
                        s.set_color(Some(TextColor::Bad));
                    }
                    self.recompute();
                }
            }
        }
    }
}
