//! Every Windows call lives here. A macOS or Linux port replaces this file.

use crate::pet::{Platform, Rect};
use std::cell::RefCell;
use std::collections::VecDeque;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::{GetModuleFileNameW, GetModuleHandleW};
use windows::Win32::System::Registry::*;
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::System::Threading::{CreateMutexW, GetCurrentProcessId};
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO, ReleaseCapture, SetCapture};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, PCWSTR, w};

pub enum Event {
    Tick,
    MouseDown,
    MouseMove,
    MouseUp,
}

type Handler = Box<dyn FnMut(Event)>;

thread_local! {
    static QUEUE: RefCell<VecDeque<Event>> = const { RefCell::new(VecDeque::new()) };
    static HANDLER: RefCell<Option<Handler>> = const { RefCell::new(None) };
}

/// Queue an event and run the handler, unless the handler is already running
/// further up the stack (Win32 calls can send messages back to us synchronously).
/// In that case the running handler drains the queue when it returns.
fn post(ev: Event) {
    QUEUE.with(|q| q.borrow_mut().push_back(ev));
    HANDLER.with(|h| {
        let Ok(mut h) = h.try_borrow_mut() else { return };
        let Some(h) = h.as_mut() else { return };
        while let Some(ev) = QUEUE.with(|q| q.borrow_mut().pop_front()) {
            h(ev);
        }
    });
}

/// Runs the message loop until `quit()`. Events also fire inside modal loops
/// such as the open tray menu, so the pet keeps moving. Returns the handler so
/// the caller drops it (and the tray icon in it) before exit.
pub fn run(handler: Handler) -> Option<Handler> {
    HANDLER.with(|h| *h.borrow_mut() = Some(handler));
    let mut msg = MSG::default();
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    HANDLER.with(|h| h.borrow_mut().take())
}

pub fn quit() {
    unsafe { PostQuitMessage(0) };
}

pub fn init_dpi() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

/// None if another instance already runs. Keep the handle alive for the process lifetime.
pub fn single_instance() -> Option<HANDLE> {
    unsafe {
        let h = CreateMutexW(None, true, w!("Local\\MiniMonster")).ok()?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let _ = CloseHandle(h);
            return None;
        }
        Some(h)
    }
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_TIMER => post(Event::Tick),
        WM_LBUTTONDOWN => post(Event::MouseDown),
        WM_MOUSEMOVE => post(Event::MouseMove),
        WM_LBUTTONUP | WM_CAPTURECHANGED => post(Event::MouseUp),
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        _ => {}
    }
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

/// Topmost per-pixel-alpha window that never takes focus: the pet, and each firework burst.
pub struct LayeredWindow {
    hwnd: HWND,
    dc: HDC,
    bitmap: HBITMAP,
    bits: *mut u32,
    pub w: i32,
    pub h: i32,
}

impl LayeredWindow {
    /// `click_through` lets every click pass, even on opaque pixels.
    pub fn new(w: i32, h: i32, click_through: bool) -> windows::core::Result<LayeredWindow> {
        unsafe {
            let instance: HINSTANCE = GetModuleHandleW(None)?.into();
            let class = w!("MiniMonsterPet");
            let wc = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(wndproc),
                hInstance: instance,
                hCursor: LoadCursorW(None, IDC_HAND)?,
                lpszClassName: class,
                ..Default::default()
            };
            RegisterClassExW(&wc);
            let hwnd = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | if click_through { WS_EX_TRANSPARENT } else { WINDOW_EX_STYLE(0) },
                class,
                w!("MiniMonster"),
                WS_POPUP,
                0,
                0,
                w,
                h,
                None,
                None,
                Some(instance),
                None,
            )?;
            let mut win = LayeredWindow { hwnd, dc: CreateCompatibleDC(None), bitmap: HBITMAP::default(), bits: std::ptr::null_mut(), w: 0, h: 0 };
            win.resize(w, h)?;
            Ok(win)
        }
    }

    pub fn resize(&mut self, w: i32, h: i32) -> windows::core::Result<()> {
        if (w, h) == (self.w, self.h) {
            return Ok(());
        }
        unsafe {
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h, // top-down rows
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = std::ptr::null_mut();
            let bitmap = CreateDIBSection(Some(self.dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)?;
            SelectObject(self.dc, bitmap.into());
            if !self.bitmap.is_invalid() {
                let _ = DeleteObject(self.bitmap.into());
            }
            self.bitmap = bitmap;
            self.bits = bits.cast();
        }
        self.w = w;
        self.h = h;
        Ok(())
    }

    /// `pixels` are premultiplied 0xAARRGGBB, exactly `w * h` of them. (x, y) is the top-left.
    pub fn present(&mut self, pixels: &[u32], x: i32, y: i32) {
        assert_eq!(pixels.len(), (self.w * self.h) as usize);
        unsafe {
            std::ptr::copy_nonoverlapping(pixels.as_ptr(), self.bits, pixels.len());
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            let _ = UpdateLayeredWindow(
                self.hwnd,
                None,
                Some(&POINT { x, y }),
                Some(&SIZE { cx: self.w, cy: self.h }),
                Some(self.dc),
                Some(&POINT { x: 0, y: 0 }),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            );
        }
    }

    pub fn set_visible(&self, visible: bool) {
        unsafe {
            let _ = ShowWindow(self.hwnd, if visible { SW_SHOWNOACTIVATE } else { SW_HIDE });
        }
    }

    pub fn keep_topmost(&self) {
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
            );
        }
    }

    pub fn set_timer_ms(&self, ms: u32) {
        unsafe { SetTimer(Some(self.hwnd), 1, ms, None) };
    }

    pub fn capture(&self) {
        unsafe { SetCapture(self.hwnd) };
    }

    pub fn release_capture(&self) {
        unsafe {
            let _ = ReleaseCapture();
        }
    }
}

impl Drop for LayeredWindow {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.hwnd);
            let _ = DeleteObject(self.bitmap.into());
            let _ = DeleteDC(self.dc);
        }
    }
}

pub fn cursor_pos() -> (i32, i32) {
    let mut p = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut p);
    }
    (p.x, p.y)
}

pub struct Monitor {
    pub rect: Rect,
    pub work: Rect,
    pub dpi: u32,
}

fn rect(r: RECT) -> Rect {
    Rect { left: r.left, top: r.top, right: r.right, bottom: r.bottom }
}

/// The monitor containing (x, y), or the nearest one.
pub fn monitor_at(x: i32, y: i32) -> Monitor {
    monitor(unsafe { MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST) })
}

pub fn primary_monitor() -> Monitor {
    monitor(unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) })
}

fn monitor(h: HMONITOR) -> Monitor {
    let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    let (mut dpi, mut _dpi_y) = (96, 96);
    unsafe {
        let _ = GetMonitorInfoW(h, &mut mi);
        let _ = GetDpiForMonitor(h, MDT_EFFECTIVE_DPI, &mut dpi, &mut _dpi_y);
    }
    Monitor { rect: rect(mi.rcMonitor), work: rect(mi.rcWork), dpi }
}

/// Top edges of other apps' windows whose title bar is visible at `x`.
pub fn platforms(x: i32) -> Vec<Platform> {
    unsafe extern "system" fn collect(h: HWND, lp: LPARAM) -> BOOL {
        unsafe { (*(lp.0 as *mut Vec<HWND>)).push(h) };
        TRUE
    }
    let mut all: Vec<HWND> = Vec::new();
    let own_pid = unsafe { GetCurrentProcessId() };
    unsafe {
        let _ = EnumWindows(Some(collect), LPARAM(&mut all as *mut _ as isize));
    }
    all.into_iter()
        .filter_map(|h| unsafe {
            if !IsWindowVisible(h).as_bool() || IsIconic(h).as_bool() {
                return None;
            }
            if GetWindowLongW(h, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 != 0 {
                return None;
            }
            // Cheap rectangle first. It includes the invisible resize border
            // (about 7 px on Windows 10/11), so DWM gives the visible edges after.
            let mut r = RECT::default();
            GetWindowRect(h, &mut r).ok()?;
            if r.right - r.left < 100 || r.bottom - r.top < 50 || x < r.left || x >= r.right {
                return None;
            }
            let _ = DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, (&mut r as *mut RECT).cast(), size_of::<RECT>() as u32);
            if x < r.left || x >= r.right {
                return None;
            }
            let mut pid = 0;
            GetWindowThreadProcessId(h, Some(&mut pid));
            if pid == own_pid {
                return None;
            }
            // Cloaked: UWP ghosts and windows on other virtual desktops.
            let mut cloaked = 0u32;
            let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, (&mut cloaked as *mut u32).cast(), 4);
            if cloaked != 0 {
                return None;
            }
            // Covered by another window at this spot?
            if GetAncestor(WindowFromPoint(POINT { x, y: r.top + 2 }), GA_ROOT) != h {
                return None;
            }
            Some(Platform { id: h.0 as usize as u64, y: r.top, x0: r.left, x1: r.right })
        })
        .collect()
}

/// A fullscreen game, video or presentation is running.
pub fn fullscreen_busy() -> bool {
    matches!(
        unsafe { SHQueryUserNotificationState() },
        Ok(QUNS_BUSY | QUNS_RUNNING_D3D_FULL_SCREEN | QUNS_PRESENTATION_MODE)
    )
}

pub fn user_idle_secs() -> u32 {
    let mut li = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    unsafe {
        if !GetLastInputInfo(&mut li).as_bool() {
            return 0;
        }
        GetTickCount().wrapping_sub(li.dwTime) / 1000
    }
}

const RUN_KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const RUN_VALUE: PCWSTR = w!("MiniMonster");

fn exe_command() -> Vec<u16> {
    let mut buf = vec![0u16; 32768];
    let n = unsafe { GetModuleFileNameW(None, &mut buf) } as usize;
    let quoted = format!("\"{}\"", String::from_utf16_lossy(&buf[..n]));
    quoted.encode_utf16().chain([0]).collect()
}

/// Current autostart command line, if any.
fn autostart_value() -> Option<Vec<u16>> {
    let mut buf = vec![0u16; 32768];
    let mut size = (buf.len() * 2) as u32;
    let err = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, RUN_KEY, RUN_VALUE, RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr().cast()), Some(&mut size))
    };
    (err == ERROR_SUCCESS).then(|| {
        buf.truncate(size as usize / 2);
        buf
    })
}

pub fn autostart_enabled() -> bool {
    autostart_value().is_some()
}

pub fn set_autostart(on: bool) {
    unsafe {
        if on {
            let cmd = exe_command();
            let _ = RegSetKeyValueW(HKEY_CURRENT_USER, RUN_KEY, RUN_VALUE, REG_SZ.0, Some(cmd.as_ptr().cast()), (cmd.len() * 2) as u32);
        } else {
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_KEY, RUN_VALUE);
        }
    }
}

/// The exe is portable: if autostart points at an old location, point it here.
pub fn fix_autostart_path() {
    if autostart_value().is_some_and(|v| v != exe_command()) {
        set_autostart(true);
    }
}

pub fn open_folder(path: &std::path::Path) {
    let _ = std::process::Command::new("explorer.exe").arg(path).spawn();
}

#[cfg(test)]
mod tests {
    /// Manual check against the real desktop:
    /// cargo test platforms_smoke -- --ignored --nocapture
    #[test]
    #[ignore]
    fn platforms_smoke() {
        super::init_dpi();
        let m = super::primary_monitor();
        for x in [m.rect.left + 300, (m.rect.left + m.rect.right) / 2, m.rect.right - 300] {
            let t = std::time::Instant::now();
            let p = super::platforms(x);
            println!("x={x}: {} platforms in {:?}: {p:?}", p.len(), t.elapsed());
        }
    }
}
