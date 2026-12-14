//! Showing the Metro build of Ship of Harkinian over the app's window.
//!
//! The app starts SoH with METRO_PARENT_HWND set to its own window. The Metro build
//! then makes its game window (class "N64GAME") a hidden, borderless tool window (see
//! the shipwright-metro fork, metro/libultraship.patch). From here we keep that window
//! exactly over the game area: placed in screen coordinates, moved when the app's
//! window moves or resizes, hidden when it's minimized, and raised above it when it's
//! activated. Metro 5+ shows and hides its window itself when asked (WM_APP + 0x4E);
//! older builds are shown and hidden from here.
//!
//! It's deliberately not a child (or owned) window of ours: across processes, Windows
//! ties the two programs' input together, and then dragging any of the app's windows
//! waits on SoH's frames. Moves and resizes are sent with SWP_ASYNCWINDOWPOS, so the app
//! never waits on SoH for them.
//!
//! Stacking: whenever Windows puts the app's window in front (activating it, clicking
//! its title bar, starting a drag), the game window has to go back above it. We watch
//! the app window's own messages for that (a subclass, `install`), and lift the game with
//! "topmost, then not topmost", which lands it at the top of the normal windows. That
//! is allowed from a background program (a plain HWND_TOP from SoH's side isn't, so the
//! app's window ended up covering it). Also async: the app never waits.
//!
//! Windows only; elsewhere these do nothing.

#[derive(Clone, Copy, Debug, serde::Deserialize)]
#[cfg_attr(not(windows), allow(dead_code))]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[cfg(windows)]
mod imp {
    use super::Rect;
    use std::sync::Mutex;

    type Hwnd = isize;
    const SWP_NOSIZE: u32 = 0x0001;
    const SWP_NOMOVE: u32 = 0x0002;
    const SWP_NOACTIVATE: u32 = 0x0010;
    const SWP_SHOWWINDOW: u32 = 0x0040;
    const SWP_HIDEWINDOW: u32 = 0x0080;
    const SWP_ASYNCWINDOWPOS: u32 = 0x4000;
    const SWP_NOZORDER: u32 = 0x0004;
    const WM_WINDOWPOSCHANGED: u32 = 0x0047;
    /// F11 pressed in the game window (the Metro build posts it to us).
    const WM_METRO_F11: u32 = 0x8000 + 0x4D;

    static ON_F11: std::sync::OnceLock<Box<dyn Fn() + Send + Sync>> = std::sync::OnceLock::new();

    /// What to do when F11 is pressed while the game window has the keyboard.
    pub fn on_fullscreen_key(f: Box<dyn Fn() + Send + Sync>) {
        let _ = ON_F11.set(f);
    }
    const HWND_TOPMOST: Hwnd = -1;
    const HWND_NOTOPMOST: Hwnd = -2;

    #[repr(C)]
    struct Point {
        x: i32,
        y: i32,
    }

    #[link(name = "user32")]
    extern "system" {
        fn FindWindowExW(parent: Hwnd, after: Hwnd, class: *const u16, title: *const u16) -> Hwnd;
        fn GetWindowThreadProcessId(hwnd: Hwnd, pid: *mut u32) -> u32;
        fn SetWindowPos(hwnd: Hwnd, after: Hwnd, x: i32, y: i32, cx: i32, cy: i32, flags: u32) -> i32;
        fn ClientToScreen(hwnd: Hwnd, p: *mut Point) -> i32;
        fn IsIconic(hwnd: Hwnd) -> i32;
        fn IsWindow(hwnd: Hwnd) -> i32;
        fn SetForegroundWindow(hwnd: Hwnd) -> i32;
        fn GetForegroundWindow() -> Hwnd;
        fn PostMessageW(hwnd: Hwnd, msg: u32, wparam: usize, lparam: isize) -> i32;
        fn IsWindowVisible(hwnd: Hwnd) -> i32;
    }

    /// Show (1) / hide (0) request the Metro build (5+) handles for its own window.
    const WM_METRO_SHOW: u32 = 0x8000 + 0x4E;
    static SELF_SHOWN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

    /// Whether the running SoH shows and hides its window itself when asked (Metro 5+),
    /// rather than us doing it from outside.
    pub fn set_self_shown(on: bool) {
        SELF_SHOWN.store(on, std::sync::atomic::Ordering::Relaxed);
    }

    #[link(name = "comctl32")]
    extern "system" {
        fn SetWindowSubclass(hwnd: Hwnd, proc_: SubclassProc, id: usize, data: usize) -> i32;
        fn DefSubclassProc(hwnd: Hwnd, msg: u32, wparam: usize, lparam: isize) -> isize;
    }

    type SubclassProc = extern "system" fn(Hwnd, u32, usize, isize, usize, usize) -> isize;

    #[repr(C)]
    struct WindowPos {
        hwnd: Hwnd,
        after: Hwnd,
        x: i32,
        y: i32,
        cx: i32,
        cy: i32,
        flags: u32,
    }

    /// Where the game area is (client pixels of the app's window), or None when the
    /// game isn't on screen; and what we last sent: (window, screen rect or hidden).
    struct Embed {
        area: Option<(i32, i32, i32, i32)>,
        sent: Option<(Hwnd, Option<(i32, i32, i32, i32)>)>,
        at: std::time::Instant,
    }
    static STATE: Mutex<Option<Embed>> = Mutex::new(None);

    /// SoH's game window: a top-level "N64GAME" window of an SoH we started.
    fn game_window() -> Option<Hwnd> {
        let pids = crate::soh::pids();
        if pids.is_empty() {
            return None;
        }
        let class: Vec<u16> = "N64GAME".encode_utf16().chain(Some(0)).collect();
        let mut h = 0;
        loop {
            h = unsafe { FindWindowExW(0, h, class.as_ptr(), std::ptr::null()) };
            if h == 0 {
                return None;
            }
            let mut pid = 0u32;
            unsafe { GetWindowThreadProcessId(h, &mut pid) };
            if pids.contains(&pid) {
                return Some(h);
            }
        }
    }

    /// Put the game window where it belongs now. Only what changed is sent (plus a
    /// refresh every few seconds, in case SoH moved its own window).
    fn sync(parent: Hwnd, st: &mut Embed, force: bool) -> bool {
        let Some(game) = game_window() else { return false };
        let want = match st.area {
            Some((x, y, w, h)) if parent != 0 && unsafe { IsWindow(parent) != 0 && IsIconic(parent) == 0 } => {
                let mut p = Point { x, y };
                unsafe { ClientToScreen(parent, &mut p) };
                Some((p.x, p.y, w, h))
            }
            _ => None,
        };
        let same = st.sent == Some((game, want)) && st.at.elapsed() < std::time::Duration::from_secs(3);
        if same && !force {
            return true;
        }
        st.sent = Some((game, want));
        st.at = std::time::Instant::now();
        let flags = SWP_NOACTIVATE | SWP_NOZORDER | SWP_ASYNCWINDOWPOS;
        let itself = SELF_SHOWN.load(std::sync::atomic::Ordering::Relaxed);
        unsafe {
            match want {
                Some((x, y, w, h)) if itself => {
                    SetWindowPos(game, 0, x, y, w, h, flags);
                    if IsWindowVisible(game) == 0 {
                        PostMessageW(game, WM_METRO_SHOW, 1, 0);
                    }
                }
                Some((x, y, w, h)) => {
                    SetWindowPos(game, 0, x, y, w, h, flags | SWP_SHOWWINDOW);
                }
                None if itself => {
                    PostMessageW(game, WM_METRO_SHOW, 0, 0);
                }
                None => {
                    SetWindowPos(game, 0, 0, 0, 0, 0, flags | SWP_NOMOVE | SWP_NOSIZE | SWP_HIDEWINDOW);
                }
            };
        }
        true
    }

    /// Put the game window on top of the other (non-topmost) windows, above ours, without
    /// activating it.
    fn to_top() {
        if let Some(game) = game_window() {
            let f = SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_ASYNCWINDOWPOS;
            unsafe {
                SetWindowPos(game, HWND_TOPMOST, 0, 0, 0, 0, f);
                SetWindowPos(game, HWND_NOTOPMOST, 0, 0, 0, 0, f);
            }
        }
    }

    /// The app's window moved, resized or changed place in the stacking order.
    extern "system" fn on_message(hwnd: Hwnd, msg: u32, wparam: usize, lparam: isize, _id: usize, _data: usize) -> isize {
        if msg == WM_METRO_F11 {
            if let Some(f) = ON_F11.get() {
                f();
            }
            return 0;
        }
        if msg == WM_WINDOWPOSCHANGED && lparam != 0 {
            let wp = unsafe { &*(lparam as *const WindowPos) };
            if wp.flags & (SWP_NOMOVE | SWP_NOSIZE) != (SWP_NOMOVE | SWP_NOSIZE) || wp.flags & (SWP_SHOWWINDOW | SWP_HIDEWINDOW) != 0 {
                follow(hwnd);
            }
            if wp.flags & SWP_NOZORDER == 0 {
                raise(hwnd);
            }
        }
        unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
    }

    /// Watch the app's window (call once, on its thread).
    pub fn install(parent: isize) {
        if parent != 0 {
            unsafe { SetWindowSubclass(parent, on_message, 0x4D45_5452, 0) };
        }
    }

    fn with<T>(f: impl FnOnce(&mut Embed) -> T) -> T {
        let mut s = STATE.lock().unwrap();
        f(s.get_or_insert_with(|| Embed { area: None, sent: None, at: std::time::Instant::now() }))
    }

    /// Show the game over `rect` (client pixels of the app's window), or hide it.
    pub fn place(parent: isize, rect: Option<Rect>) -> bool {
        let area = rect.map(|r| (r.x.round() as i32, r.y.round() as i32, r.width.round().max(1.0) as i32, r.height.round().max(1.0) as i32));
        let (ok, shown) = with(|st| {
            let was = st.area.is_some();
            st.area = area;
            (sync(parent, st, false), !was && area.is_some())
        });
        if ok && shown {
            to_top();
        }
        ok
    }


    /// The app's window moved, resized, was minimized or restored: follow it.
    fn follow(parent: isize) {
        with(|st| {
            if st.area.is_some() || st.sent.is_some_and(|s| s.1.is_some()) {
                sync(parent, st, false);
            }
        });
    }

    /// The app's window came to the front: put the game back on top of it.
    fn raise(parent: isize) {
        let shown = with(|st| {
            if st.area.is_some() {
                sync(parent, st, true);
            }
            st.area.is_some()
        });
        if shown {
            to_top();
        }
    }

    /// Keyboard to the game.
    pub fn focus(_parent: isize) {
        if let Some(game) = game_window() {
            unsafe { SetForegroundWindow(game) };
        }
    }

    /// Keyboard back to the app. If SoH has it, SoH hands it back itself when it's
    /// paused (only the foreground program may; from here Windows would just flash the
    /// app's taskbar button).
    pub fn unfocus(parent: isize) {
        let fg = unsafe { GetForegroundWindow() };
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(fg, &mut pid) };
        if crate::soh::pids().contains(&pid) {
            return;
        }
        unsafe { SetForegroundWindow(parent) };
    }

    /// Whether one of the app's own windows is in the foreground (asked from the
    /// emulator thread: the page's focus events can miss focus coming back from SoH).
    pub fn app_foreground() -> bool {
        let fg = unsafe { GetForegroundWindow() };
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(fg, &mut pid) };
        pid == std::process::id()
    }
}

#[cfg(not(windows))]
mod imp {
    use super::Rect;
    pub fn place(_parent: isize, _rect: Option<Rect>) -> bool {
        false
    }
    pub fn focus(_parent: isize) {}
    pub fn unfocus(_parent: isize) {}
    pub fn install(_parent: isize) {}
    pub fn on_fullscreen_key(_f: Box<dyn Fn() + Send + Sync>) {}
    pub fn set_self_shown(_on: bool) {}
    pub fn app_foreground() -> bool {
        false
    }
}

pub use imp::{app_foreground, focus, install, on_fullscreen_key, place, set_self_shown, unfocus};

/// The app window's native handle (0 where there isn't one).
pub fn parent_handle(window: &tauri::WebviewWindow) -> isize {
    #[cfg(windows)]
    {
        window.hwnd().map(|h| h.0 as isize).unwrap_or(0)
    }
    #[cfg(not(windows))]
    {
        let _ = window;
        0
    }
}
