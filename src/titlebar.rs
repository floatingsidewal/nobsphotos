//! A dark title bar from the first frame on Windows.
//!
//! egui asks for the dark title bar during the first frame, while eframe
//! still keeps the window hidden. When the window then opens in front,
//! Windows paints only half of the change: dark-mode white text on the old
//! light bar, until something changes focus. Here the dark bar is set
//! before the window is shown, and the frame is repainted once it shows.

#[cfg(windows)]
pub fn dark(cc: &eframe::CreationContext) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let Ok(handle) = cc.window_handle() else { return };
    let RawWindowHandle::Win32(w) = handle.as_raw() else { return };
    let hwnd = w.hwnd.get();
    set_dark(hwnd);
    // eframe shows the window after it paints the first frame. Repaint the
    // frame once it is visible; give up after five seconds.
    std::thread::spawn(move || {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::WindowsAndMessaging::IsWindowVisible;
        let h = HWND(hwnd as _);
        for _ in 0..250 {
            if unsafe { IsWindowVisible(h) }.as_bool() {
                std::thread::sleep(std::time::Duration::from_millis(30));
                set_dark(hwnd);
                refresh(hwnd);
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    });
}

#[cfg(not(windows))]
pub fn dark(_cc: &eframe::CreationContext) {}

#[cfg(windows)]
fn set_dark(hwnd: isize) {
    use windows::Win32::Foundation::HWND;
    use windows::core::BOOL;
    use windows::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};
    let on = BOOL(1);
    unsafe {
        let _ = DwmSetWindowAttribute(
            HWND(hwnd as _),
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &on as *const BOOL as *const _,
            std::mem::size_of::<BOOL>() as u32,
        );
    }
}

/// Redraw the caption in the window's real activation state.
#[cfg(windows)]
fn refresh(hwnd: isize) {
    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, PostMessageW, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE,
        SWP_NOSIZE, SWP_NOZORDER, SetWindowPos, WM_NCACTIVATE,
    };
    let h = HWND(hwnd as _);
    unsafe {
        let active = GetForegroundWindow() == h;
        let _ = SetWindowPos(h, None, 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        let _ = PostMessageW(Some(h), WM_NCACTIVATE, WPARAM(!active as usize), LPARAM(0));
        let _ = PostMessageW(Some(h), WM_NCACTIVATE, WPARAM(active as usize), LPARAM(0));
    }
}
