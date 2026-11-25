//! Profiling aid for F4 (slow UI Automation reads on Chromium pages), not part of the product: run it on the agent
//! desktop (doppeldesk `launch`) next to the window to measure, it writes its timings to a file.
//! `uia_profile.exe <window title part> <output file>`
use std::fmt::Write as _;
use std::time::Instant;
use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx};
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowTextW, IsWindowVisible};
use windows::core::BOOL;

unsafe extern "system" fn collect(h: HWND, l: LPARAM) -> BOOL {
    unsafe { (*(l.0 as *mut Vec<HWND>)).push(h) };
    true.into()
}

fn find_window(part: &str) -> Option<HWND> {
    let mut all: Vec<HWND> = Vec::new();
    let _ = unsafe { EnumWindows(Some(collect), LPARAM(&mut all as *mut _ as isize)) };
    all.into_iter().find(|&h| {
        let mut buf = [0u16; 512];
        let n = unsafe { GetWindowTextW(h, &mut buf) } as usize;
        unsafe { IsWindowVisible(h) }.as_bool() && String::from_utf16_lossy(&buf[..n]).to_lowercase().contains(&part.to_lowercase())
    })
}

#[derive(Default)]
struct Live {
    nodes: usize,
    nav_ms: f64,
    prop_ms: f64,
}

/// The way ui_tree walks today: control view walker, one call per property and per step.
unsafe fn live(w: &IUIAutomationTreeWalker, el: &IUIAutomationElement, full: bool, s: &mut Live, cap: usize) {
    if s.nodes >= cap {
        return;
    }
    s.nodes += 1;
    let t = Instant::now();
    unsafe {
        let _ = el.CurrentControlType();
        let _ = el.CurrentName();
        let _ = el.CurrentAutomationId();
        if full {
            let _ = el.GetCurrentPropertyValue(UIA_ValueValuePropertyId);
            let _ = el.CurrentIsEnabled();
            let _ = el.CurrentIsOffscreen();
            let _ = el.CurrentBoundingRectangle();
        }
    }
    s.prop_ms += t.elapsed().as_secs_f64() * 1000.0;
    let t = Instant::now();
    let mut c = unsafe { w.GetFirstChildElement(el) }.ok();
    s.nav_ms += t.elapsed().as_secs_f64() * 1000.0;
    while let Some(x) = c {
        unsafe { live(w, &x, full, s, cap) };
        if s.nodes >= cap {
            return;
        }
        let t = Instant::now();
        c = unsafe { w.GetNextSiblingElement(&x) }.ok();
        s.nav_ms += t.elapsed().as_secs_f64() * 1000.0;
    }
}

/// Walk a cached subtree (no cross-process calls): count nodes and read the cached properties.
unsafe fn cached(el: &IUIAutomationElement, n: &mut usize) {
    *n += 1;
    unsafe {
        let _ = el.CachedControlType();
        let _ = el.CachedName();
        let _ = el.CachedAutomationId();
        let _ = el.CachedIsOffscreen();
        let _ = el.CachedBoundingRectangle();
        if let Ok(kids) = el.GetCachedChildren() {
            for i in 0..kids.Length().unwrap_or(0) {
                if let Ok(k) = kids.GetElement(i) {
                    cached(&k, n);
                }
            }
        }
    }
}

fn props(cr: &IUIAutomationCacheRequest, full: bool) {
    let mut ids = vec![UIA_ControlTypePropertyId, UIA_NamePropertyId, UIA_AutomationIdPropertyId];
    if full {
        ids.extend([UIA_ValueValuePropertyId, UIA_IsEnabledPropertyId, UIA_IsOffscreenPropertyId, UIA_BoundingRectanglePropertyId]);
    }
    for id in ids {
        let _ = unsafe { cr.AddProperty(id) };
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (part, out) = (args.get(1).cloned().unwrap_or_default(), args.get(2).cloned().unwrap_or("uia_profile.txt".into()));
    let mut r = String::new();
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let uia: IUIAutomation = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER).expect("uia");
        let Some(h) = find_window(&part) else {
            std::fs::write(&out, format!("no window with {part:?}\n")).ok();
            return;
        };
        let root = uia.ElementFromHandle(h).expect("root");
        let walker = uia.ControlViewWalker().expect("walker");
        let cond = uia.ControlViewCondition().expect("cond");
        for round in 0..2 {
            for (name, full, cap) in [("live find-mode props (3)", false, 5000), ("live tree-mode props (7)", true, 3000)] {
                let mut s = Live::default();
                let t = Instant::now();
                live(&walker, &root, full, &mut s, cap);
                let ms = t.elapsed().as_secs_f64() * 1000.0;
                let _ = writeln!(r, "r{round} {name}: {} nodes, {ms:.0} ms (props {:.0}, nav {:.0}), {:.3} ms/node",
                    s.nodes, s.prop_ms, s.nav_ms, ms / s.nodes.max(1) as f64);
            }
            for (name, full) in [("cached subtree, 3 props", false), ("cached subtree, 7 props", true)] {
                let cr = uia.CreateCacheRequest().expect("cr");
                props(&cr, full);
                let _ = cr.SetTreeScope(TreeScope_Subtree);
                let _ = cr.SetTreeFilter(&cond);
                let t = Instant::now();
                let got = root.BuildUpdatedCache(&cr);
                let fetch = t.elapsed().as_secs_f64() * 1000.0;
                let mut n = 0;
                let t = Instant::now();
                if let Ok(g) = &got {
                    cached(g, &mut n);
                }
                let walk = t.elapsed().as_secs_f64() * 1000.0;
                let _ = writeln!(r, "r{round} {name}: {n} nodes, fetch {fetch:.0} ms, walk {walk:.1} ms, ok={}", got.is_ok());
            }
            let cr = uia.CreateCacheRequest().expect("cr");
            props(&cr, false);
            let t = Instant::now();
            let all = root.FindAllBuildCache(TreeScope_Descendants, &cond, &cr);
            let ms = t.elapsed().as_secs_f64() * 1000.0;
            let _ = writeln!(r, "r{round} FindAllBuildCache descendants, 3 props: {} nodes, {ms:.0} ms",
                all.as_ref().map(|a| a.Length().unwrap_or(-1)).unwrap_or(-1));
        }
    }
    std::fs::write(&out, r).ok();
}
