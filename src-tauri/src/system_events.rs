use serde::{Deserialize, Serialize};

pub const WM_TIMECHANGE_MSG: u32 = 0x001E;
pub const WM_POWERBROADCAST_MSG: u32 = 0x0218;
pub const PBT_APMRESUMESUSPEND_PARAM: usize = 0x0007;
pub const PBT_APMRESUMEAUTOMATIC_PARAM: usize = 0x0012;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SystemWakeEvent {
    PowerResume,
    TimeOrTimezoneChanged,
}

/// Pure classifier for Windows broadcast messages relevant to prayer timer accuracy.
pub fn classify_win32_message(msg: u32, wparam: usize) -> Option<SystemWakeEvent> {
    match msg {
        WM_TIMECHANGE_MSG => Some(SystemWakeEvent::TimeOrTimezoneChanged),
        WM_POWERBROADCAST_MSG
            if wparam == PBT_APMRESUMEAUTOMATIC_PARAM || wparam == PBT_APMRESUMESUSPEND_PARAM =>
        {
            Some(SystemWakeEvent::PowerResume)
        }
        _ => None,
    }
}

/// Spawns a zero-polling background listener for Windows `WM_POWERBROADCAST` (sleep/hibernate resume)
/// and `WM_TIMECHANGE` (system clock / timezone change) events.
#[cfg(windows)]
pub fn spawn_system_event_watcher<F>(on_event: F)
where
    F: Fn(SystemWakeEvent) + Send + Sync + 'static,
{
    use std::ptr;
    use std::sync::OnceLock;

    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, RegisterClassW,
        TranslateMessage, MSG, WNDCLASSW, WS_OVERLAPPED,
    };

    static CALLBACK: OnceLock<Box<dyn Fn(SystemWakeEvent) + Send + Sync>> = OnceLock::new();
    let _ = CALLBACK.set(Box::new(on_event));

    unsafe extern "system" fn wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if let Some(event) = classify_win32_message(msg, wparam) {
            if let Some(cb) = CALLBACK.get() {
                cb(event);
            }
        }
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }

    std::thread::Builder::new()
        .name("notch-prayer-win32-events".to_string())
        .spawn(move || unsafe {
            let class_name: Vec<u16> = "NotchPrayerSystemEventWindow\0".encode_utf16().collect();
            let wnd_class = WNDCLASSW {
                style: 0,
                lpfnWndProc: Some(wnd_proc),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: ptr::null_mut(),
                hIcon: ptr::null_mut(),
                hCursor: ptr::null_mut(),
                hbrBackground: ptr::null_mut(),
                lpszMenuName: ptr::null(),
                lpszClassName: class_name.as_ptr(),
            };

            // Ignore error if class was already registered in this process.
            RegisterClassW(&wnd_class);

            // Hidden top-level window (NOT HWND_MESSAGE) so Windows delivers broadcast
            // WM_POWERBROADCAST and WM_TIMECHANGE messages.
            let hwnd = CreateWindowExW(
                0,
                class_name.as_ptr(),
                class_name.as_ptr(),
                WS_OVERLAPPED,
                0,
                0,
                0,
                0,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null(),
            );
            if hwnd.is_null() {
                return;
            }

            let mut msg: MSG = std::mem::zeroed();
            while GetMessageW(&mut msg, ptr::null_mut(), 0, 0) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        })
        .ok();
}

#[cfg(not(windows))]
pub fn spawn_system_event_watcher<F>(_on_event: F)
where
    F: Fn(SystemWakeEvent) + Send + Sync + 'static,
{
    // Non-Windows platforms do not use Win32 WM_POWERBROADCAST / WM_TIMECHANGE.
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_power_resume_and_timechange_messages() {
        assert_eq!(
            classify_win32_message(WM_POWERBROADCAST_MSG, PBT_APMRESUMEAUTOMATIC_PARAM),
            Some(SystemWakeEvent::PowerResume)
        );
        assert_eq!(
            classify_win32_message(WM_POWERBROADCAST_MSG, PBT_APMRESUMESUSPEND_PARAM),
            Some(SystemWakeEvent::PowerResume)
        );
        assert_eq!(
            classify_win32_message(WM_TIMECHANGE_MSG, 0),
            Some(SystemWakeEvent::TimeOrTimezoneChanged)
        );
        // Suspend or unrelated messages must be ignored.
        assert_eq!(classify_win32_message(WM_POWERBROADCAST_MSG, 0x0004), None);
        assert_eq!(classify_win32_message(0x0001, 0), None);
    }
}
