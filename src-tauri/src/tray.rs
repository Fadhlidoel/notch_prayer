use chrono::Utc;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager};

use crate::click_through::{
    apply_click_through, NotchMode, SharedNotchState, EVENT_INTERACTION_CHANGED,
};
use crate::config::SharedConfigState;
use crate::prayer::SharedPrayerState;
use crate::scheduler::{
    PrayerName, ReminderEventPayload, ReminderKind, ScheduledTarget, SchedulerSnapshot,
    SharedSchedulerState, EVENT_PRAYER_REMINDER_TRIGGERED,
};
use crate::window::position_window_top_center;
use crate::{apply_autostart, EVENT_CONFIG_UPDATED};

pub const TRAY_ID: &str = "notch-prayer-tray";
pub const MENU_TOGGLE_NOTCH: &str = "tray_toggle_notch";
pub const MENU_OPEN_SETTINGS: &str = "tray_open_settings";
pub const MENU_TEST_AZAN: &str = "tray_test_azan";
pub const MENU_TOGGLE_SOUND: &str = "tray_toggle_sound";
pub const MENU_TOGGLE_AUTOSTART: &str = "tray_toggle_autostart";
pub const MENU_QUIT: &str = "tray_quit";

pub const EVENT_TRAY_OPEN_SETTINGS: &str = "tray:open-settings";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    ToggleNotch,
    OpenSettings,
    TestAzan,
    ToggleSound,
    ToggleAutostart,
    Quit,
}

impl TrayAction {
    pub fn from_menu_id(id: &str) -> Option<Self> {
        match id {
            MENU_TOGGLE_NOTCH => Some(Self::ToggleNotch),
            MENU_OPEN_SETTINGS => Some(Self::OpenSettings),
            MENU_TEST_AZAN => Some(Self::TestAzan),
            MENU_TOGGLE_SOUND => Some(Self::ToggleSound),
            MENU_TOGGLE_AUTOSTART => Some(Self::ToggleAutostart),
            MENU_QUIT => Some(Self::Quit),
            _ => None,
        }
    }
}

pub fn sound_menu_label(enabled: bool) -> &'static str {
    if enabled {
        "Suara Azan: Aktif"
    } else {
        "Suara Azan: Mati"
    }
}

pub fn autostart_menu_label(enabled: bool) -> &'static str {
    if enabled {
        "Jalankan saat Startup: Aktif"
    } else {
        "Jalankan saat Startup: Mati"
    }
}

pub fn build_test_azan_payload(
    scheduler: &SharedSchedulerState,
    azan_sound_enabled: bool,
) -> ReminderEventPayload {
    let now = Utc::now();
    let current_snapshot = scheduler.snapshot();
    let target = current_snapshot
        .next_target
        .clone()
        .map(|mut t| {
            t.kind = ReminderKind::Azan;
            t
        })
        .unwrap_or_else(|| ScheduledTarget {
            prayer: PrayerName::Maghrib,
            prayer_label: "Maghrib".to_string(),
            kind: ReminderKind::Azan,
            trigger_at_unix: now.timestamp(),
            trigger_at_rfc3339: now.to_rfc3339(),
            prayer_time_local: now.format("%H:%M").to_string(),
            prayer_time_rfc3339: now.to_rfc3339(),
            prayer_time_unix: now.timestamp(),
            pre_azan_minutes: 0,
        });

    ReminderEventPayload {
        target,
        fired_at_unix: now.timestamp(),
        azan_sound_enabled,
        next_snapshot: current_snapshot,
    }
}

fn ensure_notch_visible_and_mode(app: &AppHandle, mode: NotchMode, pinned: bool) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = position_window_top_center(&window);

        if let Some(notch_state) = app.try_state::<SharedNotchState>() {
            let result = notch_state.lock().ok().map(|mut guard| {
                let click_through = if pinned && mode == NotchMode::Expanded {
                    guard.set_expanded_pinned()
                } else {
                    guard.set_mode(mode)
                };
                (click_through, guard.snapshot())
            });
            if let Some((click_through, snapshot)) = result {
                if let Some(ignore) = click_through {
                    let _ = apply_click_through(&window, ignore);
                } else {
                    let _ = apply_click_through(&window, snapshot.click_through_active);
                }
                let _ = window.emit(EVENT_INTERACTION_CHANGED, snapshot);
            }
        }
    }
}

fn handle_toggle_notch(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let is_visible = window.is_visible().unwrap_or(true);
        if is_visible {
            let _ = window.hide();
        } else {
            ensure_notch_visible_and_mode(app, NotchMode::Collapsed, false);
        }
    }
}

fn handle_open_settings(app: &AppHandle) {
    ensure_notch_visible_and_mode(app, NotchMode::Expanded, true);
    let _ = app.emit(EVENT_TRAY_OPEN_SETTINGS, ());
}

fn handle_test_azan(app: &AppHandle) {
    let sound_enabled = app
        .try_state::<SharedConfigState>()
        .and_then(|s| s.lock().ok().map(|g| g.get().azan_sound_enabled))
        .unwrap_or(true);

    let payload = if let Some(scheduler) = app.try_state::<SharedSchedulerState>() {
        build_test_azan_payload(&scheduler, sound_enabled)
    } else {
        let now = Utc::now();
        ReminderEventPayload {
            target: ScheduledTarget {
                prayer: PrayerName::Maghrib,
                prayer_label: "Maghrib".to_string(),
                kind: ReminderKind::Azan,
                trigger_at_unix: now.timestamp(),
                trigger_at_rfc3339: now.to_rfc3339(),
                prayer_time_local: now.format("%H:%M").to_string(),
                prayer_time_rfc3339: now.to_rfc3339(),
                prayer_time_unix: now.timestamp(),
                pre_azan_minutes: 0,
            },
            fired_at_unix: now.timestamp(),
            azan_sound_enabled: sound_enabled,
            next_snapshot: SchedulerSnapshot {
                next_target: None,
                seconds_until_trigger: None,
            },
        }
    };

    ensure_notch_visible_and_mode(app, NotchMode::Alert, false);
    let _ = app.emit(EVENT_PRAYER_REMINDER_TRIGGERED, &payload);
}

fn handle_toggle_sound(app: &AppHandle, sound_item: &MenuItem<tauri::Wry>) {
    let Some(config_state) = app.try_state::<SharedConfigState>() else {
        return;
    };

    let updated = {
        let Ok(mut guard) = config_state.lock() else {
            return;
        };
        let mut next = guard.get();
        next.azan_sound_enabled = !next.azan_sound_enabled;
        guard.save(next).ok()
    };

    if let Some(saved) = updated {
        let _ = sound_item.set_text(sound_menu_label(saved.azan_sound_enabled));
        if let (Some(prayer_state), Some(scheduler)) = (
            app.try_state::<SharedPrayerState>(),
            app.try_state::<SharedSchedulerState>(),
        ) {
            if let Ok(pguard) = prayer_state.lock() {
                if let Some(active) = pguard.active() {
                    scheduler.reschedule_with_schedule(active, &saved);
                }
            }
        }
        let _ = app.emit(EVENT_CONFIG_UPDATED, &saved);
    }
}

fn handle_toggle_autostart(app: &AppHandle, autostart_item: &MenuItem<tauri::Wry>) {
    let Some(config_state) = app.try_state::<SharedConfigState>() else {
        return;
    };

    let next_enabled = {
        let Ok(guard) = config_state.lock() else {
            return;
        };
        !guard.get().autostart_enabled
    };

    if apply_autostart(app, next_enabled).is_err() {
        return;
    }

    let updated = {
        let Ok(mut guard) = config_state.lock() else {
            return;
        };
        let mut next = guard.get();
        next.autostart_enabled = next_enabled;
        guard.save(next).ok()
    };

    if let Some(saved) = updated {
        let _ = autostart_item.set_text(autostart_menu_label(saved.autostart_enabled));
        let _ = app.emit(EVENT_CONFIG_UPDATED, &saved);
    }
}

pub fn setup_system_tray(
    app: &AppHandle,
    initial_sound_enabled: bool,
    initial_autostart_enabled: bool,
) -> Result<(), String> {
    let toggle_item = MenuItem::with_id(
        app,
        MENU_TOGGLE_NOTCH,
        "Tampilkan/Sembunyikan Notch",
        true,
        None::<&str>,
    )
    .map_err(|e| e.to_string())?;

    let settings_item = MenuItem::with_id(
        app,
        MENU_OPEN_SETTINGS,
        "Atur Lokasi",
        true,
        None::<&str>,
    )
    .map_err(|e| e.to_string())?;

    let test_azan_item = MenuItem::with_id(
        app,
        MENU_TEST_AZAN,
        "Test Notif Azan",
        true,
        None::<&str>,
    )
    .map_err(|e| e.to_string())?;

    let sound_item = MenuItem::with_id(
        app,
        MENU_TOGGLE_SOUND,
        sound_menu_label(initial_sound_enabled),
        true,
        None::<&str>,
    )
    .map_err(|e| e.to_string())?;

    let autostart_item = MenuItem::with_id(
        app,
        MENU_TOGGLE_AUTOSTART,
        autostart_menu_label(initial_autostart_enabled),
        true,
        None::<&str>,
    )
    .map_err(|e| e.to_string())?;

    let separator = PredefinedMenuItem::separator(app).map_err(|e| e.to_string())?;

    let quit_item =
        MenuItem::with_id(app, MENU_QUIT, "Keluar", true, None::<&str>).map_err(|e| e.to_string())?;

    let menu = Menu::with_items(
        app,
        &[
            &toggle_item,
            &settings_item,
            &test_azan_item,
            &sound_item,
            &autostart_item,
            &separator,
            &quit_item,
        ],
    )
    .map_err(|e| e.to_string())?;

    let sound_item_for_events = sound_item.clone();
    let autostart_item_for_events = autostart_item.clone();
    let mut builder = TrayIconBuilder::with_id(TRAY_ID)
        .tooltip("Notch Prayer")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(move |app, event| {
            match TrayAction::from_menu_id(event.id().as_ref()) {
                Some(TrayAction::ToggleNotch) => handle_toggle_notch(app),
                Some(TrayAction::OpenSettings) => handle_open_settings(app),
                Some(TrayAction::TestAzan) => handle_test_azan(app),
                Some(TrayAction::ToggleSound) => handle_toggle_sound(app, &sound_item_for_events),
                Some(TrayAction::ToggleAutostart) => {
                    handle_toggle_autostart(app, &autostart_item_for_events)
                }
                Some(TrayAction::Quit) => app.exit(0),
                None => {}
            }
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                ensure_notch_visible_and_mode(tray.app_handle(), NotchMode::Expanded, true);
            }
        });

    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }

    builder.build(app).map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn maps_all_tray_menu_ids_to_real_actions() {
        assert_eq!(
            TrayAction::from_menu_id(MENU_TOGGLE_NOTCH),
            Some(TrayAction::ToggleNotch)
        );
        assert_eq!(
            TrayAction::from_menu_id(MENU_OPEN_SETTINGS),
            Some(TrayAction::OpenSettings)
        );
        assert_eq!(
            TrayAction::from_menu_id(MENU_TEST_AZAN),
            Some(TrayAction::TestAzan)
        );
        assert_eq!(
            TrayAction::from_menu_id(MENU_TOGGLE_SOUND),
            Some(TrayAction::ToggleSound)
        );
        assert_eq!(
            TrayAction::from_menu_id(MENU_TOGGLE_AUTOSTART),
            Some(TrayAction::ToggleAutostart)
        );
        assert_eq!(TrayAction::from_menu_id(MENU_QUIT), Some(TrayAction::Quit));
        assert_eq!(TrayAction::from_menu_id("unknown"), None);
    }

    #[test]
    fn sound_menu_label_reflects_toggle_state() {
        assert_eq!(sound_menu_label(true), "Suara Azan: Aktif");
        assert_eq!(sound_menu_label(false), "Suara Azan: Mati");
    }

    #[test]
    fn autostart_menu_label_reflects_toggle_state() {
        assert_eq!(autostart_menu_label(true), "Jalankan saat Startup: Aktif");
        assert_eq!(autostart_menu_label(false), "Jalankan saat Startup: Mati");
    }

    #[tokio::test]
    async fn test_azan_payload_always_forces_azan_kind_and_respects_sound_toggle() {
        let scheduler = Arc::new(crate::scheduler::PrayerScheduler::spawn_on_current_tokio(
            |_| {},
        ));
        let payload_on = build_test_azan_payload(&scheduler, true);
        assert_eq!(payload_on.target.kind, ReminderKind::Azan);
        assert!(payload_on.azan_sound_enabled);

        let payload_off = build_test_azan_payload(&scheduler, false);
        assert_eq!(payload_off.target.kind, ReminderKind::Azan);
        assert!(!payload_off.azan_sound_enabled);
    }
}
