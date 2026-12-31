// SPDX-License-Identifier: MIT
//! Background work for the view: thumbnails (IShellItemImageFactory) and per-file icons (programs, shortcuts).
//! The newest requests are served first, so scrolling quickly does not queue up work for rows long gone.

use crate::shell::Pidl;
use lbf_ui::UiHandle;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use windows::Win32::Foundation::SIZE;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Shell::*;

/// What to work on: a shell item, or a disk path (turned into one on the worker — parsing thousands of paths on
/// the UI thread would hold up big folders).
pub enum Target {
    Item(Pidl),
    Path(std::path::PathBuf),
}

impl Target {
    fn resolve(self) -> Option<Pidl> {
        match self {
            Target::Item(p) => Some(p),
            Target::Path(p) => Pidl::from_path(&p),
        }
    }
}

pub enum Job {
    Icon { pane: usize, generation: u64, idx: usize, item: Target },
    Thumb { pane: usize, generation: u64, idx: usize, item: Target, size: i32 },
}

pub enum Done {
    Icon {
        pane: usize,
        generation: u64,
        idx: usize,
        icon: i32,
    },
    /// A `size`×`size` 32-bit bitmap (HBITMAP), owned by the receiver.
    Thumb {
        pane: usize,
        generation: u64,
        idx: usize,
        bitmap: isize,
    },
}

#[derive(Clone)]
pub struct Pool {
    q: Arc<(Mutex<VecDeque<Job>>, Condvar)>,
    /// Current generation per pane; older jobs are dropped.
    gens: Arc<[AtomicU64; 2]>,
}

/// A square canvas with the image centred on it (image lists need equal sizes).
fn square(src: HBITMAP, size: i32) -> Option<HBITMAP> {
    // SAFETY: GDI objects are created, used and released here; `src` is deleted by the caller.
    unsafe {
        let mut bm = BITMAP::default();
        if GetObjectW(HGDIOBJ(src.0), std::mem::size_of::<BITMAP>() as i32, Some(&mut bm as *mut _ as *mut _)) == 0 {
            return None;
        }
        let bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size,
                biHeight: -size,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let screen = GetDC(None);
        let mut bits = std::ptr::null_mut();
        let dst = CreateDIBSection(Some(screen), &bi, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
        let (dc_src, dc_dst) = (CreateCompatibleDC(Some(screen)), CreateCompatibleDC(Some(screen)));
        ReleaseDC(None, screen);
        let (os, od) = (SelectObject(dc_src, HGDIOBJ(src.0)), SelectObject(dc_dst, HGDIOBJ(dst.0)));
        let (w, h) = (bm.bmWidth.min(size), bm.bmHeight.abs().min(size));
        let blend = BLENDFUNCTION { BlendOp: 0, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: 1 /* AC_SRC_ALPHA */ };
        let _ = AlphaBlend(dc_dst, (size - w) / 2, (size - h) / 2, w, h, dc_src, 0, 0, w, h, blend);
        SelectObject(dc_src, os);
        SelectObject(dc_dst, od);
        let _ = DeleteDC(dc_src);
        let _ = DeleteDC(dc_dst);
        Some(dst)
    }
}

pub fn thumbnail(item: &Pidl, size: i32) -> Option<isize> {
    // SAFETY: COM on this worker thread; the returned bitmap is converted and released.
    unsafe {
        let f: IShellItemImageFactory = SHCreateItemFromIDList(item.as_ptr()).ok()?;
        // Without BIGGERSIZEOK: a bigger picture would be cut off by `square`.
        let b = f.GetImage(SIZE { cx: size, cy: size }, SIIGBF_RESIZETOFIT).ok()?;
        let sq = square(b, size);
        let _ = DeleteObject(HGDIOBJ(b.0));
        sq.map(|h| h.0 as isize)
    }
}

impl Pool {
    pub fn new(threads: usize, ui: UiHandle, msg: u32) -> Pool {
        let p = Pool { q: Arc::new((Mutex::new(VecDeque::new()), Condvar::new())), gens: Arc::new([AtomicU64::new(0), AtomicU64::new(0)]) };
        for _ in 0..threads {
            let p2 = p.clone();
            std::thread::spawn(move || {
                let _com = lbf_win::com::ComGuard::sta();
                loop {
                    let job = {
                        let (m, cv) = &*p2.q;
                        let mut q = m.lock().unwrap_or_else(|e| e.into_inner());
                        loop {
                            if let Some(j) = q.pop_back() {
                                break j;
                            }
                            q = cv.wait(q).unwrap_or_else(|e| e.into_inner());
                        }
                    };
                    let current = |pane: usize, g: u64| p2.gens[pane.min(1)].load(Ordering::Relaxed) == g;
                    match job {
                        Job::Icon { pane, generation, idx, item } if current(pane, generation) => {
                            if let Some(item) = item.resolve() {
                                ui.post(msg, Done::Icon { pane, generation, idx, icon: crate::shell::icon_of(&item) });
                            }
                        }
                        Job::Thumb { pane, generation, idx, item, size } if current(pane, generation) => {
                            if let Some(b) = item.resolve().and_then(|i| thumbnail(&i, size)) {
                                ui.post(msg, Done::Thumb { pane, generation, idx, bitmap: b });
                            }
                        }
                        _ => {}
                    }
                }
            });
        }
        p
    }

    /// A pane moved on: forget its queued work.
    pub fn set_gen(&self, pane: usize, g: u64) {
        self.gens[pane.min(1)].store(g, Ordering::Relaxed);
        let (m, _) = &*self.q;
        m.lock().unwrap_or_else(|e| e.into_inner()).retain(|j| match j {
            Job::Icon { pane: p, .. } | Job::Thumb { pane: p, .. } => *p != pane,
        });
    }

    pub fn push(&self, j: Job) {
        let (m, cv) = &*self.q;
        m.lock().unwrap_or_else(|e| e.into_inner()).push_back(j);
        cv.notify_one();
    }
}
