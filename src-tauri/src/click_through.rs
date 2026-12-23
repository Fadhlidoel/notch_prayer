use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::{Emitter, WebviewWindow};

use crate::window;

/// Logical dimensions of the top-center hover trigger strip when the notch is collapsed.
pub const DEFAULT_HOVER_WIDTH_LOGICAL: f64 = 156.0;
pub const DEFAULT_HOVER_HEIGHT_LOGICAL: f64 = 16.0;
/// Logical dimensions of the interactive panel when expanded or showing an azan alert.
pub const EXPANDED_PANEL_WIDTH_LOGICAL: f64 = 344.0;
pub const EXPANDED_PANEL_HEIGHT_LOGICAL: f64 = 196.0;
/// Polling interval for lightweight Win32 cursor hit-testing.
pub const HOVER_POLL_INTERVAL_MS: u64 = 80;

pub const EVENT_INTERACTION_CHANGED: &str = "notch:interaction-changed";

/// Visual and interaction modes of the floating notch widget.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum NotchMode {
    Collapsed,
    Expanded,
    Alert,
}

/// Serializable snapshot of the notch interaction state.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct NotchStateSnapshot {
    pub mode: NotchMode,
    pub hovering_notch_zone: bool,
    pub click_through_active: bool,
}

/// Physical-pixel rectangle used for DPI-aware cursor hit-testing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PhysicalRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl PhysicalRect {
    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }
}

/// Pure rule: click-through is enabled ONLY in `Collapsed` mode when the cursor
/// is NOT inside the notch hover trigger zone.
pub fn should_click_through(mode: NotchMode, hovering_notch_zone: bool) -> bool {
    match mode {
        NotchMode::Collapsed => !hovering_notch_zone,
        NotchMode::Expanded | NotchMode::Alert => false,
    }
}

/// Computes the physical-pixel hover trigger rectangle centered along the top edge of the window.
pub fn calculate_hover_zone_rect(
    window_pos: (i32, i32),
    window_width: u32,
    scale_factor: f64,
    zone_width_logical: f64,
    zone_height_logical: f64,
) -> PhysicalRect {
    let safe_scale = if scale_factor.is_finite() && scale_factor > 0.0 {
        scale_factor
    } else {
        1.0
    };
    let raw_width = (zone_width_logical * safe_scale).round().max(1.0) as i64;
    let clamped_width = raw_width.min(window_width as i64).max(1) as i32;
    let height = (zone_height_logical * safe_scale).round().max(1.0) as i32;

    let offset_x = ((window_width as i64 - clamped_width as i64) / 2) as i32;
    let left = window_pos.0.saturating_add(offset_x);
    let top = window_pos.1;

    PhysicalRect {
        left,
        top,
        right: left.saturating_add(clamped_width),
        bottom: top.saturating_add(height),
    }
}

/// Result of a cursor hit-test tick in `NotchInteractionState::on_cursor_hit`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CursorTickOutcome {
    pub click_through_changed: Option<bool>,
    pub state_changed: bool,
    pub snapshot: NotchStateSnapshot,
}

/// Thread-safe state machine governing notch mode, hover auto-open/auto-close,
/// azan alert enter-then-leave dismissal, and Win32 click-through status.
#[derive(Debug)]
pub struct NotchInteractionState {
    mode: NotchMode,
    hovering_notch_zone: bool,
    click_through_active: bool,
    /// Tracks whether the cursor has entered the panel while in `Alert` mode.
    /// In `Alert` mode, auto-close only triggers after cursor enters AND then leaves.
    alert_cursor_entered: bool,
    /// When `Expanded` is opened remotely (e.g. from System Tray "Atur Lokasi"),
    /// keep it open until the user explicitly closes it or enters-and-leaves (if not pinned).
    pinned_open: bool,
    /// Prevents immediate re-opening if the user explicitly clicked "Tutup" while
    /// the cursor is still inside the top-center trigger strip.
    require_leave_before_reopen: bool,
}

impl Default for NotchInteractionState {
    fn default() -> Self {
        Self::new()
    }
}

impl NotchInteractionState {
    pub fn new() -> Self {
        Self {
            mode: NotchMode::Collapsed,
            hovering_notch_zone: false,
            click_through_active: true,
            alert_cursor_entered: false,
            pinned_open: false,
            require_leave_before_reopen: false,
        }
    }

    pub fn snapshot(&self) -> NotchStateSnapshot {
        NotchStateSnapshot {
            mode: self.mode,
            hovering_notch_zone: self.hovering_notch_zone,
            click_through_active: self.click_through_active,
        }
    }

    /// Transitions to a new `NotchMode`. Returns `Some(new_click_through)` if the
    /// click-through state changed and must be applied to the OS window.
    pub fn set_mode(&mut self, mode: NotchMode) -> Option<bool> {
        self.mode = mode;
        self.pinned_open = false;
        match mode {
            NotchMode::Collapsed => {
                self.hovering_notch_zone = false;
                self.alert_cursor_entered = false;
                self.require_leave_before_reopen = true;
            }
            NotchMode::Expanded => {
                self.alert_cursor_entered = false;
                self.require_leave_before_reopen = false;
            }
            NotchMode::Alert => {
                // Alert stays open until clicked OR cursor enters and then leaves.
                self.alert_cursor_entered = false;
                self.require_leave_before_reopen = false;
            }
        }
        let next = should_click_through(self.mode, self.hovering_notch_zone);
        if next != self.click_through_active {
            self.click_through_active = next;
            Some(next)
        } else {
            None
        }
    }

    /// Opens `Expanded` mode pinned (used when triggered from System Tray "Atur Lokasi"
    /// where the cursor is at the taskbar, not inside the top notch).
    pub fn set_expanded_pinned(&mut self) -> Option<bool> {
        let changed = self.set_mode(NotchMode::Expanded);
        self.pinned_open = true;
        changed
    }

    pub fn set_pinned_open(&mut self, pinned: bool) {
        self.pinned_open = pinned;
    }

    /// Updates whether the cursor is currently inside the collapsed notch hover zone.
    /// Returns `Some(new_click_through)` when the click-through state changes.
    pub fn set_hovering_notch_zone(&mut self, hovering: bool) -> Option<bool> {
        if self.hovering_notch_zone == hovering {
            return None;
        }
        self.hovering_notch_zone = hovering;
        let next = should_click_through(self.mode, self.hovering_notch_zone);
        if next != self.click_through_active {
            self.click_through_active = next;
            Some(next)
        } else {
            None
        }
    }

    /// Processes a cursor hit-test tick according to the two notch interaction rules:
    /// 1. Idle (`Collapsed` / `Expanded`): opens automatically when cursor enters the
    ///    notch area and closes automatically when cursor leaves the expanded panel.
    /// 2. Azan Alert (`Alert`): stays open until explicitly dismissed by click OR until
    ///    the cursor enters the alert panel and then leaves it.
    pub fn on_cursor_hit(&mut self, is_inside: bool) -> CursorTickOutcome {
        let prev_snapshot = self.snapshot();

        match self.mode {
            NotchMode::Collapsed => {
                if !is_inside {
                    self.require_leave_before_reopen = false;
                    self.hovering_notch_zone = false;
                } else if !self.require_leave_before_reopen {
                    self.mode = NotchMode::Expanded;
                    self.hovering_notch_zone = true;
                    self.pinned_open = false;
                }
            }
            NotchMode::Expanded => {
                self.hovering_notch_zone = is_inside;
                if !is_inside && !self.pinned_open {
                    self.mode = NotchMode::Collapsed;
                    self.hovering_notch_zone = false;
                }
            }
            NotchMode::Alert => {
                self.hovering_notch_zone = is_inside;
                if is_inside {
                    self.alert_cursor_entered = true;
                } else if self.alert_cursor_entered {
                    // Cursor entered the alert panel and now left -> dismiss automatically.
                    self.mode = NotchMode::Collapsed;
                    self.hovering_notch_zone = false;
                    self.alert_cursor_entered = false;
                }
            }
        }

        let next_click_through = should_click_through(self.mode, self.hovering_notch_zone);
        let click_through_changed = if next_click_through != self.click_through_active {
            self.click_through_active = next_click_through;
            Some(next_click_through)
        } else {
            None
        };

        let snapshot = self.snapshot();
        CursorTickOutcome {
            click_through_changed,
            state_changed: snapshot != prev_snapshot,
            snapshot,
        }
    }

    /// Explicit override for click-through (used by diagnostics / manual control).
    pub fn set_click_through_explicit(&mut self, click_through: bool) -> Option<bool> {
        if self.click_through_active == click_through {
            return None;
        }
        self.click_through_active = click_through;
        Some(click_through)
    }
}

pub type SharedNotchState = Arc<Mutex<NotchInteractionState>>;

/// Applies click-through to both Tauri (`set_ignore_cursor_events`) and Win32 `GWL_EXSTYLE`
/// (`WS_EX_TRANSPARENT` + `WS_EX_LAYERED`), preserving `WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE`.
pub fn apply_click_through(window: &WebviewWindow, click_through: bool) -> Result<(), String> {
    window
        .set_ignore_cursor_events(click_through)
        .map_err(|e| format!("set_ignore_cursor_events({click_through}) failed: {e}"))?;

    #[cfg(windows)]
    {
        let hwnd = window
            .hwnd()
            .map_err(|e| format!("failed to acquire Win32 HWND: {e}"))?;
        window::win32::apply_click_through_to_hwnd(hwnd.0, click_through)?;
    }

    Ok(())
}

#[cfg(windows)]
fn get_cursor_physical_pos() -> Option<(i32, i32)> {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;

    let mut pt = POINT { x: 0, y: 0 };
    let ok = unsafe { GetCursorPos(&mut pt) };
    if ok != 0 {
        Some((pt.x, pt.y))
    } else {
        None
    }
}

/// Spawns a low-overhead background thread that monitors cursor position across all notch modes:
/// - `Collapsed`: opens `Expanded` when cursor enters the thin top-center strip.
/// - `Expanded`: closes back to `Collapsed` (with click-through) once cursor leaves the panel.
/// - `Alert`: stays open until clicked OR until cursor enters the alert panel and then leaves.
pub fn spawn_hover_watcher(window: WebviewWindow, state: SharedNotchState) {
    #[cfg(windows)]
    {
        let _ = std::thread::Builder::new()
            .name("notch-hover-watcher".to_string())
            .spawn(move || {
                let mut last_cursor: Option<(i32, i32)> = None;
                let mut last_mode = NotchMode::Collapsed;
                loop {
                    std::thread::sleep(Duration::from_millis(HOVER_POLL_INTERVAL_MS));

                    if !window.is_visible().unwrap_or(true) {
                        continue;
                    }

                    let mode = match state.lock() {
                        Ok(guard) => guard.snapshot().mode,
                        Err(_) => continue,
                    };

                    let Some((cx, cy)) = get_cursor_physical_pos() else {
                        continue;
                    };

                    // Skip window geometry queries when the cursor has not moved and mode is unchanged.
                    if last_cursor == Some((cx, cy)) && last_mode == mode {
                        continue;
                    }
                    last_cursor = Some((cx, cy));
                    last_mode = mode;

                    let Ok(outer_pos) = window.outer_position() else {
                        continue;
                    };
                    let Ok(outer_size) = window.outer_size() else {
                        continue;
                    };
                    let Ok(scale_factor) = window.scale_factor() else {
                        continue;
                    };

                    let (zone_w, zone_h) = match mode {
                        NotchMode::Collapsed => {
                            (DEFAULT_HOVER_WIDTH_LOGICAL, DEFAULT_HOVER_HEIGHT_LOGICAL)
                        }
                        NotchMode::Expanded | NotchMode::Alert => {
                            (EXPANDED_PANEL_WIDTH_LOGICAL, EXPANDED_PANEL_HEIGHT_LOGICAL)
                        }
                    };

                    let hit_rect = calculate_hover_zone_rect(
                        (outer_pos.x, outer_pos.y),
                        outer_size.width,
                        scale_factor,
                        zone_w,
                        zone_h,
                    );
                    let is_inside = hit_rect.contains(cx, cy);

                    let outcome = match state.lock() {
                        Ok(mut guard) => guard.on_cursor_hit(is_inside),
                        Err(_) => continue,
                    };

                    if let Some(next_click_through) = outcome.click_through_changed {
                        let _ = apply_click_through(&window, next_click_through);
                    }
                    if outcome.state_changed {
                        let _ = window.emit(EVENT_INTERACTION_CHANGED, outcome.snapshot);
                    }
                }
            });
    }

    #[cfg(not(windows))]
    {
        let _ = (window, state);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn should_click_through_rules_by_mode_and_hover() {
        assert!(should_click_through(NotchMode::Collapsed, false));
        assert!(!should_click_through(NotchMode::Collapsed, true));
        assert!(!should_click_through(NotchMode::Expanded, false));
        assert!(!should_click_through(NotchMode::Expanded, true));
        assert!(!should_click_through(NotchMode::Alert, false));
        assert!(!should_click_through(NotchMode::Alert, true));
    }

    #[test]
    fn idle_hover_opens_and_auto_closes_when_cursor_leaves() {
        let mut state = NotchInteractionState::new();
        assert_eq!(state.snapshot().mode, NotchMode::Collapsed);
        assert!(state.snapshot().click_through_active);

        // Cursor enters top strip -> opens Expanded and disables click-through.
        let enter = state.on_cursor_hit(true);
        assert_eq!(enter.snapshot.mode, NotchMode::Expanded);
        assert_eq!(enter.click_through_changed, Some(false));
        assert!(enter.state_changed);

        // Cursor stays inside expanded panel -> stays Expanded.
        let stay = state.on_cursor_hit(true);
        assert_eq!(stay.snapshot.mode, NotchMode::Expanded);
        assert!(!stay.state_changed);

        // Cursor leaves expanded panel -> auto-closes to Collapsed and restores click-through.
        let leave = state.on_cursor_hit(false);
        assert_eq!(leave.snapshot.mode, NotchMode::Collapsed);
        assert_eq!(leave.click_through_changed, Some(true));
        assert!(leave.snapshot.click_through_active);
        assert!(leave.state_changed);
    }

    #[test]
    fn alert_stays_open_until_clicked_or_cursor_enters_then_leaves() {
        let mut state = NotchInteractionState::new();
        state.set_mode(NotchMode::Alert);
        assert_eq!(state.snapshot().mode, NotchMode::Alert);

        // Cursor is outside and has never entered -> Alert MUST stay open!
        let outside1 = state.on_cursor_hit(false);
        assert_eq!(outside1.snapshot.mode, NotchMode::Alert);
        assert!(!outside1.snapshot.click_through_active);

        // Cursor enters Alert panel -> stays open, marks alert_cursor_entered = true.
        let entered = state.on_cursor_hit(true);
        assert_eq!(entered.snapshot.mode, NotchMode::Alert);
        assert!(entered.snapshot.hovering_notch_zone);

        // Cursor now leaves Alert panel -> auto-closes to Collapsed and restores click-through!
        let left = state.on_cursor_hit(false);
        assert_eq!(left.snapshot.mode, NotchMode::Collapsed);
        assert_eq!(left.click_through_changed, Some(true));
        assert!(left.snapshot.click_through_active);
    }

    #[test]
    fn pinned_expanded_settings_does_not_auto_close_from_taskbar() {
        let mut state = NotchInteractionState::new();
        state.set_expanded_pinned();
        assert_eq!(state.snapshot().mode, NotchMode::Expanded);

        // Cursor is still at bottom-right taskbar (outside notch) -> stays open.
        let outside = state.on_cursor_hit(false);
        assert_eq!(outside.snapshot.mode, NotchMode::Expanded);

        // Explicit close collapses cleanly.
        assert_eq!(state.set_mode(NotchMode::Collapsed), Some(true));
        assert_eq!(state.snapshot().mode, NotchMode::Collapsed);
    }

    #[test]
    fn state_machine_transitions_correctly() {
        let mut state = NotchInteractionState::new();
        assert_eq!(
            state.snapshot(),
            NotchStateSnapshot {
                mode: NotchMode::Collapsed,
                hovering_notch_zone: false,
                click_through_active: true,
            }
        );

        assert_eq!(state.set_hovering_notch_zone(true), Some(false));
        assert!(!state.snapshot().click_through_active);
        assert_eq!(state.set_hovering_notch_zone(true), None);

        assert_eq!(state.set_hovering_notch_zone(false), Some(true));
        assert!(state.snapshot().click_through_active);

        assert_eq!(state.set_mode(NotchMode::Expanded), Some(false));
        assert!(!state.snapshot().click_through_active);

        assert_eq!(state.set_mode(NotchMode::Alert), None);
        assert!(!state.snapshot().click_through_active);

        assert_eq!(state.set_mode(NotchMode::Collapsed), Some(true));
        assert!(state.snapshot().click_through_active);
        assert!(!state.snapshot().hovering_notch_zone);
    }

    #[test]
    fn hover_zone_rect_scales_at_100_125_and_150_percent_dpi() {
        // 100% DPI
        let r100 = calculate_hover_zone_rect((780, 0), 360, 1.0, 156.0, 16.0);
        assert_eq!(
            r100,
            PhysicalRect {
                left: 882,
                top: 0,
                right: 1038,
                bottom: 16,
            }
        );
        assert!(r100.contains(960, 4));
        assert!(!r100.contains(800, 5));
        assert!(!r100.contains(960, 16));

        // 125% DPI (window width 360 * 1.25 = 450)
        let r125 = calculate_hover_zone_rect((735, 0), 450, 1.25, 156.0, 16.0);
        // 156 * 1.25 = 195, 16 * 1.25 = 20, offset = (450 - 195)/2 = 127
        assert_eq!(
            r125,
            PhysicalRect {
                left: 862,
                top: 0,
                right: 1057,
                bottom: 20,
            }
        );
        assert!(r125.contains(960, 10));
        assert!(!r125.contains(960, 20));

        // 150% DPI (window width 360 * 1.5 = 540)
        let r150 = calculate_hover_zone_rect((780, 0), 540, 1.5, 156.0, 16.0);
        assert_eq!(
            r150,
            PhysicalRect {
                left: 933,
                top: 0,
                right: 1167,
                bottom: 24,
            }
        );
        assert!(r150.contains(1050, 12));
        assert!(!r150.contains(1050, 24));
    }

    #[test]
    fn hover_zone_rect_works_on_secondary_multi_monitor_negative_and_positive_origins() {
        // Left secondary monitor with negative X origin (-1920, 0)
        let left_mon = calculate_hover_zone_rect((-1140, 0), 360, 1.0, 156.0, 16.0);
        assert_eq!(left_mon.left, -1038);
        assert_eq!(left_mon.right, -882);
        assert!(left_mon.contains(-960, 8));
        assert!(!left_mon.contains(-800, 8));

        // Right secondary monitor with positive X origin (+1920, 0)
        let right_mon = calculate_hover_zone_rect((2700, 0), 360, 1.0, 156.0, 16.0);
        assert_eq!(right_mon.left, 2802);
        assert_eq!(right_mon.right, 2958);
        assert!(right_mon.contains(2880, 8));
    }

    #[test]
    fn hover_zone_clamps_width_and_handles_invalid_scale() {
        let rect = calculate_hover_zone_rect((0, 0), 100, 0.0, 156.0, 16.0);
        assert_eq!(
            rect,
            PhysicalRect {
                left: 0,
                top: 0,
                right: 100,
                bottom: 16,
            }
        );
    }
}
