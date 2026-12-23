use serde::{Deserialize, Serialize};
use tauri::{PhysicalPosition, WebviewWindow};

/// Default logical dimensions for the floating notch host window.
pub const NOTCH_WINDOW_WIDTH: u32 = 360;
pub const NOTCH_WINDOW_HEIGHT: u32 = 220;

/// Snapshot of the floating notch window configuration for diagnostics and validation.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WindowDiagnostics {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub scale_factor_x100: u32,
    pub decorated: bool,
    pub always_on_top: bool,
    pub resizable: bool,
    pub has_toolwindow_style: bool,
    pub has_noactivate_style: bool,
    pub has_appwindow_style: bool,
    pub has_transparent_style: bool,
}

/// Computes the top-center physical `(x, y)` coordinates for a window of `window_width`
/// placed on a monitor at `monitor_pos` with dimensions `monitor_size`.
pub fn calculate_top_center_position(
    monitor_pos: (i32, i32),
    monitor_size: (u32, u32),
    window_width: u32,
) -> (i32, i32) {
    let offset_x = (monitor_size.0 as i64 - window_width as i64) / 2;
    let x = monitor_pos.0.saturating_add(offset_x as i32);
    let y = monitor_pos.1;
    (x, y)
}

#[cfg(windows)]
pub mod win32 {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetWindowLongPtrW, SetWindowLongPtrW, SetWindowPos, GWL_EXSTYLE, HWND_TOPMOST,
        SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, WS_EX_APPWINDOW,
        WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
    };

    /// Applies `WS_EX_TOOLWINDOW` and `WS_EX_NOACTIVATE` while removing `WS_EX_APPWINDOW`
    /// so the window never appears in the taskbar / Alt+Tab and never steals focus.
    pub fn apply_notch_ex_style_bits(current_ex_style: isize) -> isize {
        let mut style = current_ex_style;
        style |= (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE) as isize;
        style &= !(WS_EX_APPWINDOW as isize);
        style
    }

    /// Toggles `WS_EX_TRANSPARENT` (and ensures `WS_EX_LAYERED` when enabling click-through)
    /// while preserving `WS_EX_TOOLWINDOW` and `WS_EX_NOACTIVATE`.
    pub fn apply_click_through_ex_style_bits(current_ex_style: isize, click_through: bool) -> isize {
        let mut style = apply_notch_ex_style_bits(current_ex_style);
        if click_through {
            style |= (WS_EX_LAYERED | WS_EX_TRANSPARENT) as isize;
        } else {
            style &= !(WS_EX_TRANSPARENT as isize);
        }
        style
    }

    pub fn has_style_flag(ex_style: isize, flag: u32) -> bool {
        (ex_style & (flag as isize)) != 0
    }

    pub fn read_ex_style(hwnd: HWND) -> isize {
        unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) }
    }

    pub fn apply_notch_styles_to_hwnd(hwnd: HWND) -> Result<isize, String> {
        let current = read_ex_style(hwnd);
        let updated = apply_notch_ex_style_bits(current);
        unsafe {
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, updated);
            let ok = SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
            if ok == 0 {
                return Err("SetWindowPos failed while applying notch styles".to_string());
            }
        }
        Ok(read_ex_style(hwnd))
    }

    pub fn apply_click_through_to_hwnd(hwnd: HWND, click_through: bool) -> Result<isize, String> {
        let current = read_ex_style(hwnd);
        let updated = apply_click_through_ex_style_bits(current, click_through);
        unsafe {
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, updated);
            let ok = SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
            if ok == 0 {
                return Err("SetWindowPos failed while updating click-through style".to_string());
            }
        }
        Ok(read_ex_style(hwnd))
    }
}

/// Positions the notch window at the top-center of the primary monitor (falling back to current monitor).
pub fn position_window_top_center(window: &WebviewWindow) -> Result<(i32, i32), String> {
    let monitor = window
        .primary_monitor()
        .map_err(|e| format!("failed to query primary monitor: {e}"))?
        .or_else(|| window.current_monitor().ok().flatten())
        .ok_or_else(|| "no monitor detected".to_string())?;

    let monitor_pos = monitor.position();
    let monitor_size = monitor.size();
    let outer_size = window
        .outer_size()
        .map_err(|e| format!("failed to query window outer size: {e}"))?;

    let (x, y) = calculate_top_center_position(
        (monitor_pos.x, monitor_pos.y),
        (monitor_size.width, monitor_size.height),
        outer_size.width,
    );

    window
        .set_position(PhysicalPosition::new(x, y))
        .map_err(|e| format!("failed to position window top-center: {e}"))?;

    Ok((x, y))
}

/// Applies all floating notch window settings (Tauri APIs + Win32 extended styles + top-center placement).
pub fn configure_notch_window(window: &WebviewWindow) -> Result<(), String> {
    window
        .set_decorations(false)
        .map_err(|e| format!("set_decorations failed: {e}"))?;
    window
        .set_always_on_top(true)
        .map_err(|e| format!("set_always_on_top failed: {e}"))?;
    window
        .set_skip_taskbar(true)
        .map_err(|e| format!("set_skip_taskbar failed: {e}"))?;
    window
        .set_resizable(false)
        .map_err(|e| format!("set_resizable failed: {e}"))?;
    let _ = window.set_shadow(false);

    position_window_top_center(window)?;

    #[cfg(windows)]
    {
        let hwnd = window
            .hwnd()
            .map_err(|e| format!("failed to acquire Win32 HWND: {e}"))?;
        win32::apply_notch_styles_to_hwnd(hwnd.0)?;
    }

    Ok(())
}

/// Reads the live window state and Win32 extended style flags for validation.
pub fn read_window_diagnostics(window: &WebviewWindow) -> Result<WindowDiagnostics, String> {
    let pos = window
        .outer_position()
        .map_err(|e| format!("outer_position failed: {e}"))?;
    let size = window
        .outer_size()
        .map_err(|e| format!("outer_size failed: {e}"))?;
    let scale = window
        .scale_factor()
        .map_err(|e| format!("scale_factor failed: {e}"))?;
    let decorated = window
        .is_decorated()
        .map_err(|e| format!("is_decorated failed: {e}"))?;
    let always_on_top = window
        .is_always_on_top()
        .map_err(|e| format!("is_always_on_top failed: {e}"))?;
    let resizable = window
        .is_resizable()
        .map_err(|e| format!("is_resizable failed: {e}"))?;

    #[cfg(windows)]
    let (has_toolwindow_style, has_noactivate_style, has_appwindow_style, has_transparent_style) = {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            WS_EX_APPWINDOW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
        };
        let hwnd = window
            .hwnd()
            .map_err(|e| format!("failed to acquire Win32 HWND: {e}"))?;
        let ex_style = win32::read_ex_style(hwnd.0);
        (
            win32::has_style_flag(ex_style, WS_EX_TOOLWINDOW),
            win32::has_style_flag(ex_style, WS_EX_NOACTIVATE),
            win32::has_style_flag(ex_style, WS_EX_APPWINDOW),
            win32::has_style_flag(ex_style, WS_EX_TRANSPARENT),
        )
    };

    #[cfg(not(windows))]
    let (has_toolwindow_style, has_noactivate_style, has_appwindow_style, has_transparent_style) =
        (false, false, false, false);

    Ok(WindowDiagnostics {
        x: pos.x,
        y: pos.y,
        width: size.width,
        height: size.height,
        scale_factor_x100: (scale * 100.0).round() as u32,
        decorated,
        always_on_top,
        resizable,
        has_toolwindow_style,
        has_noactivate_style,
        has_appwindow_style,
        has_transparent_style,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn top_center_standard_1080p_monitor() {
        let pos = calculate_top_center_position((0, 0), (1920, 1080), 360);
        assert_eq!(pos, (780, 0));
    }

    #[test]
    fn top_center_scaled_4k_monitor() {
        let pos = calculate_top_center_position((0, 0), (3840, 2160), 540);
        assert_eq!(pos, (1650, 0));
    }

    #[test]
    fn top_center_offset_monitor_origin() {
        let pos = calculate_top_center_position((-1920, 100), (1920, 1080), 360);
        assert_eq!(pos, (-1140, 100));
    }

    #[test]
    fn top_center_window_wider_than_monitor_does_not_underflow() {
        let pos = calculate_top_center_position((0, 0), (300, 800), 360);
        assert_eq!(pos, (-30, 0));
    }

    #[cfg(windows)]
    #[test]
    fn win32_notch_ex_styles_set_toolwindow_noactivate_and_clear_appwindow() {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            WS_EX_APPWINDOW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
        };

        let initial = (WS_EX_APPWINDOW | WS_EX_TOPMOST) as isize;
        let updated = win32::apply_notch_ex_style_bits(initial);

        assert!(win32::has_style_flag(updated, WS_EX_TOOLWINDOW));
        assert!(win32::has_style_flag(updated, WS_EX_NOACTIVATE));
        assert!(win32::has_style_flag(updated, WS_EX_TOPMOST));
        assert!(!win32::has_style_flag(updated, WS_EX_APPWINDOW));
    }

    #[cfg(windows)]
    #[test]
    fn win32_click_through_toggles_transparent_while_preserving_notch_styles() {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            WS_EX_APPWINDOW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
        };

        let initial = WS_EX_APPWINDOW as isize;
        let enabled = win32::apply_click_through_ex_style_bits(initial, true);

        assert!(win32::has_style_flag(enabled, WS_EX_TOOLWINDOW));
        assert!(win32::has_style_flag(enabled, WS_EX_NOACTIVATE));
        assert!(win32::has_style_flag(enabled, WS_EX_LAYERED));
        assert!(win32::has_style_flag(enabled, WS_EX_TRANSPARENT));
        assert!(!win32::has_style_flag(enabled, WS_EX_APPWINDOW));

        let disabled = win32::apply_click_through_ex_style_bits(enabled, false);
        assert!(win32::has_style_flag(disabled, WS_EX_TOOLWINDOW));
        assert!(win32::has_style_flag(disabled, WS_EX_NOACTIVATE));
        assert!(!win32::has_style_flag(disabled, WS_EX_TRANSPARENT));
        assert!(!win32::has_style_flag(disabled, WS_EX_APPWINDOW));
    }

    #[cfg(windows)]
    #[test]
    fn win32_live_hwnd_applies_notch_and_click_through_styles() {
        use std::ptr::null_mut;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, WS_EX_APPWINDOW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
            WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT, WS_POPUP,
        };

        // UTF-16 null-terminated "STATIC" built-in Win32 window class
        let class_name: [u16; 7] = [
            b'S' as u16,
            b'T' as u16,
            b'A' as u16,
            b'T' as u16,
            b'I' as u16,
            b'C' as u16,
            0,
        ];
        let title: [u16; 1] = [0];

        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_APPWINDOW,
                class_name.as_ptr(),
                title.as_ptr(),
                WS_POPUP,
                0,
                0,
                360,
                220,
                null_mut(),
                null_mut(),
                null_mut(),
                null_mut(),
            )
        };
        assert!(!hwnd.is_null(), "CreateWindowExW must return a valid HWND");

        // 1. Apply p1-02 notch styles
        let after_notch = win32::apply_notch_styles_to_hwnd(hwnd)
            .expect("apply_notch_styles_to_hwnd should succeed");
        assert!(win32::has_style_flag(after_notch, WS_EX_TOOLWINDOW));
        assert!(win32::has_style_flag(after_notch, WS_EX_NOACTIVATE));
        assert!(!win32::has_style_flag(after_notch, WS_EX_APPWINDOW));

        // 2. Enable p1-03 click-through (collapsed mode)
        let after_enable = win32::apply_click_through_to_hwnd(hwnd, true)
            .expect("apply_click_through_to_hwnd(true) should succeed");
        assert!(win32::has_style_flag(after_enable, WS_EX_TRANSPARENT));
        assert!(win32::has_style_flag(after_enable, WS_EX_LAYERED));
        assert!(win32::has_style_flag(after_enable, WS_EX_TOOLWINDOW));
        assert!(win32::has_style_flag(after_enable, WS_EX_NOACTIVATE));

        // 3. Disable p1-03 click-through (hover / expanded / alert mode)
        let after_disable = win32::apply_click_through_to_hwnd(hwnd, false)
            .expect("apply_click_through_to_hwnd(false) should succeed");
        assert!(!win32::has_style_flag(after_disable, WS_EX_TRANSPARENT));
        assert!(win32::has_style_flag(after_disable, WS_EX_TOOLWINDOW));
        assert!(win32::has_style_flag(after_disable, WS_EX_NOACTIVATE));
        assert!(!win32::has_style_flag(after_disable, WS_EX_APPWINDOW));

        unsafe {
            DestroyWindow(hwnd);
        }
    }
}
