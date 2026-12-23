pub mod click_through;
pub mod config;
pub mod geolocation;
pub mod prayer;
pub mod scheduler;
pub mod system_events;
pub mod tray;
pub mod window;

use std::sync::{Arc, Mutex};

use chrono::Utc;
use tauri::{Emitter, Manager, State};
use tauri_plugin_autostart::{MacosLauncher, ManagerExt};

use click_through::{
    apply_click_through, spawn_hover_watcher, NotchInteractionState, NotchMode, NotchStateSnapshot,
    SharedNotchState, EVENT_INTERACTION_CHANGED,
};
use config::{AppConfig, ConfigStore, SharedConfigState, CONFIG_FILE_NAME};
use geolocation::detect_windows_gps_once;
use prayer::{
    calculate_validated_schedule, DailyPrayerSchedule, PrayerQueryRequest, PrayerScheduleStore,
    SharedPrayerState,
};
use scheduler::{
    PrayerScheduler, RecalculationSummary, SchedulerSnapshot, SharedSchedulerState,
    EVENT_PRAYER_REMINDER_TRIGGERED, EVENT_SCHEDULER_RECALCULATED,
};
use system_events::{spawn_system_event_watcher, SystemWakeEvent};
use tray::setup_system_tray;
use window::{
    configure_notch_window, position_window_top_center, read_window_diagnostics, WindowDiagnostics,
};

pub const EVENT_PRAYER_SCHEDULE_UPDATED: &str = "prayer:schedule-updated";
pub const EVENT_CONFIG_UPDATED: &str = "config:updated";

pub(crate) fn apply_autostart(app: &tauri::AppHandle, enabled: bool) -> Result<(), String> {
    let manager = app.autolaunch();
    if enabled {
        manager.enable().map_err(|e| e.to_string())
    } else {
        manager.disable().map_err(|e| e.to_string())
    }
}

#[tauri::command]
fn get_window_diagnostics(window: tauri::WebviewWindow) -> Result<WindowDiagnostics, String> {
    read_window_diagnostics(&window)
}

#[tauri::command]
fn reposition_notch_top_center(window: tauri::WebviewWindow) -> Result<(i32, i32), String> {
    position_window_top_center(&window)
}

#[tauri::command]
fn get_notch_state(state: State<'_, SharedNotchState>) -> Result<NotchStateSnapshot, String> {
    state
        .lock()
        .map(|guard| guard.snapshot())
        .map_err(|_| "failed to lock notch state".to_string())
}

#[tauri::command]
fn set_notch_mode(
    window: tauri::WebviewWindow,
    state: State<'_, SharedNotchState>,
    mode: NotchMode,
) -> Result<NotchStateSnapshot, String> {
    let (changed, snapshot) = {
        let mut guard = state
            .lock()
            .map_err(|_| "failed to lock notch state".to_string())?;
        let changed = guard.set_mode(mode);
        (changed, guard.snapshot())
    };

    if let Some(click_through) = changed {
        apply_click_through(&window, click_through)?;
    }
    let _ = window.emit(EVENT_INTERACTION_CHANGED, snapshot);
    Ok(snapshot)
}

#[tauri::command]
fn set_click_through(
    window: tauri::WebviewWindow,
    state: State<'_, SharedNotchState>,
    ignore: bool,
) -> Result<NotchStateSnapshot, String> {
    let snapshot = {
        let mut guard = state
            .lock()
            .map_err(|_| "failed to lock notch state".to_string())?;
        guard.set_click_through_explicit(ignore);
        guard.snapshot()
    };

    apply_click_through(&window, ignore)?;
    let _ = window.emit(EVENT_INTERACTION_CHANGED, snapshot);
    Ok(snapshot)
}

#[tauri::command]
fn get_prayer_times(request: PrayerQueryRequest) -> Result<DailyPrayerSchedule, String> {
    calculate_validated_schedule(&request).map_err(|err| err.to_string())
}

#[tauri::command]
fn update_prayer_schedule(
    app: tauri::AppHandle,
    state: State<'_, SharedPrayerState>,
    config_state: State<'_, SharedConfigState>,
    scheduler: State<'_, SharedSchedulerState>,
    request: PrayerQueryRequest,
) -> Result<DailyPrayerSchedule, String> {
    let updated = {
        let mut guard = state
            .lock()
            .map_err(|_| "failed to lock prayer schedule state".to_string())?;
        guard
            .update_from_gps(&request)
            .map_err(|err| err.to_string())?
    };

    if let Ok(cfg_guard) = config_state.lock() {
        let cfg = cfg_guard.get();
        scheduler.reschedule_with_schedule(updated.clone(), &cfg);
    }

    let _ = app.emit(EVENT_PRAYER_SCHEDULE_UPDATED, &updated);
    Ok(updated)
}

#[tauri::command]
fn get_active_prayer_schedule(
    state: State<'_, SharedPrayerState>,
) -> Result<Option<DailyPrayerSchedule>, String> {
    state
        .lock()
        .map(|guard| guard.active())
        .map_err(|_| "failed to lock prayer schedule state".to_string())
}

#[tauri::command]
fn get_app_config(state: State<'_, SharedConfigState>) -> Result<AppConfig, String> {
    state
        .lock()
        .map(|guard| guard.get())
        .map_err(|_| "failed to lock app config state".to_string())
}

#[tauri::command]
fn save_app_config(
    app: tauri::AppHandle,
    state: State<'_, SharedConfigState>,
    prayer_state: State<'_, SharedPrayerState>,
    scheduler: State<'_, SharedSchedulerState>,
    config: AppConfig,
) -> Result<AppConfig, String> {
    let saved = {
        let mut guard = state
            .lock()
            .map_err(|_| "failed to lock app config state".to_string())?;
        guard.save(config).map_err(|err| err.to_string())?
    };

    if let Ok(prayer_guard) = prayer_state.lock() {
        if let Some(active) = prayer_guard.active() {
            scheduler.reschedule_with_schedule(active, &saved);
        }
    }

    let _ = app.emit(EVENT_CONFIG_UPDATED, &saved);
    Ok(saved)
}

#[tauri::command]
fn reset_app_config(
    app: tauri::AppHandle,
    state: State<'_, SharedConfigState>,
    prayer_state: State<'_, SharedPrayerState>,
    scheduler: State<'_, SharedSchedulerState>,
) -> Result<AppConfig, String> {
    let saved = {
        let mut guard = state
            .lock()
            .map_err(|_| "failed to lock app config state".to_string())?;
        guard.reset_default().map_err(|err| err.to_string())?
    };

    if let Ok(prayer_guard) = prayer_state.lock() {
        if let Some(active) = prayer_guard.active() {
            scheduler.reschedule_with_schedule(active, &saved);
        }
    }

    let _ = app.emit(EVENT_CONFIG_UPDATED, &saved);
    Ok(saved)
}

#[tauri::command]
fn get_next_prayer_target(scheduler: State<'_, SharedSchedulerState>) -> SchedulerSnapshot {
    scheduler.snapshot()
}

#[tauri::command]
fn reschedule_prayer_timer(
    prayer_state: State<'_, SharedPrayerState>,
    config_state: State<'_, SharedConfigState>,
    scheduler: State<'_, SharedSchedulerState>,
) -> Result<SchedulerSnapshot, String> {
    let active = prayer_state
        .lock()
        .map_err(|_| "failed to lock prayer schedule state".to_string())?
        .active();
    let cfg = config_state
        .lock()
        .map_err(|_| "failed to lock app config state".to_string())?
        .get();

    Ok(match active {
        Some(schedule) => scheduler.reschedule_with_schedule(schedule, &cfg),
        None => scheduler.snapshot(),
    })
}

fn apply_detected_gps_fix(
    app: &tauri::AppHandle,
    prayer_state: &SharedPrayerState,
    config_state: &SharedConfigState,
    scheduler: &SharedSchedulerState,
    gps: prayer::GpsFix,
) -> Result<DailyPrayerSchedule, String> {
    let current_cfg = config_state
        .lock()
        .map_err(|_| "failed to lock app config state".to_string())?
        .get();

    let request = PrayerQueryRequest {
        gps: gps.clone(),
        date: None,
        method: current_cfg.calculation_method,
        adjustments: current_cfg.prayer_offsets,
    };

    let updated_schedule = {
        let mut guard = prayer_state
            .lock()
            .map_err(|_| "failed to lock prayer schedule state".to_string())?;
        guard
            .update_from_gps(&request)
            .map_err(|err| err.to_string())?
    };

    let saved_cfg = {
        let mut guard = config_state
            .lock()
            .map_err(|_| "failed to lock app config state".to_string())?;
        let mut next = guard.get();
        if let Some(label) = gps.region_label {
            next.city_name = label;
        }
        next.latitude = updated_schedule.latitude;
        next.longitude = updated_schedule.longitude;
        guard.save(next).map_err(|err| err.to_string())?
    };

    scheduler.reschedule_with_schedule(updated_schedule.clone(), &saved_cfg);
    let _ = app.emit(EVENT_CONFIG_UPDATED, &saved_cfg);
    let _ = app.emit(EVENT_PRAYER_SCHEDULE_UPDATED, &updated_schedule);
    Ok(updated_schedule)
}

fn spawn_one_shot_auto_gps(
    app: tauri::AppHandle,
    prayer_state: SharedPrayerState,
    config_state: SharedConfigState,
    scheduler: SharedSchedulerState,
) {
    std::thread::Builder::new()
        .name("notch-prayer-oneshot-gps".to_string())
        .spawn(move || {
            if let Ok(gps) = detect_windows_gps_once() {
                let _ = apply_detected_gps_fix(&app, &prayer_state, &config_state, &scheduler, gps);
            }
        })
        .ok();
}

#[tauri::command]
async fn detect_and_apply_gps_location(
    app: tauri::AppHandle,
    prayer_state: State<'_, SharedPrayerState>,
    config_state: State<'_, SharedConfigState>,
    scheduler: State<'_, SharedSchedulerState>,
) -> Result<DailyPrayerSchedule, String> {
    let gps = tokio::task::spawn_blocking(detect_windows_gps_once)
        .await
        .map_err(|err| format!("GPS task gagal dijalankan: {err}"))?
        .map_err(|err| err.to_string())?;

    apply_detected_gps_fix(&app, &prayer_state, &config_state, &scheduler, gps)
}

#[tauri::command]
fn handle_system_wake_or_time_change(
    app: tauri::AppHandle,
    prayer_state: State<'_, SharedPrayerState>,
    config_state: State<'_, SharedConfigState>,
    scheduler: State<'_, SharedSchedulerState>,
    reason: SystemWakeEvent,
) -> Option<RecalculationSummary> {
    let (updated_schedule, summary) =
        scheduler.handle_system_event(reason, Utc::now(), &prayer_state, &config_state)?;
    if summary.date_rolled_over {
        let _ = app.emit(EVENT_PRAYER_SCHEDULE_UPDATED, &updated_schedule);
    }
    let _ = app.emit(EVENT_SCHEDULER_RECALCULATED, &summary);
    Some(summary)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let notch_state: SharedNotchState = Arc::new(Mutex::new(NotchInteractionState::new()));
    let prayer_state: SharedPrayerState = Arc::new(Mutex::new(PrayerScheduleStore::new()));

    tauri::Builder::default()
        .plugin(tauri_plugin_autostart::init(
            MacosLauncher::LaunchAgent,
            None,
        ))
        .plugin(tauri_plugin_opener::init())
        .manage(notch_state.clone())
        .manage(prayer_state.clone())
        .setup(move |app| {
            let config_path = app
                .path()
                .app_config_dir()
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e.to_string()))?
                .join(CONFIG_FILE_NAME);
            let config_store = ConfigStore::load_or_init(config_path);
            let initial_cfg = config_store.get();
            let initial_sound_enabled = initial_cfg.azan_sound_enabled;
            let initial_autostart_enabled = initial_cfg.autostart_enabled;
            let config_state: SharedConfigState = Arc::new(Mutex::new(config_store));
            app.manage(config_state.clone());

            // Sync Windows autostart registry only in release builds so `tauri dev` does not register debug binaries.
            #[cfg(not(debug_assertions))]
            {
                let _ = apply_autostart(app.handle(), initial_autostart_enabled);
            }

            let app_handle = app.handle().clone();
            let scheduler: SharedSchedulerState = Arc::new(PrayerScheduler::spawn(move |payload| {
                let _ = app_handle.emit(EVENT_PRAYER_REMINDER_TRIGGERED, &payload);
            }));
            app.manage(scheduler.clone());

            setup_system_tray(app.handle(), initial_sound_enabled, initial_autostart_enabled)
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;

            // One-shot automatic GPS detection on startup (releases sensor immediately; 0% idle CPU).
            spawn_one_shot_auto_gps(
                app.handle().clone(),
                prayer_state.clone(),
                config_state.clone(),
                scheduler.clone(),
            );

            // Listen for Windows WM_POWERBROADCAST (sleep/hibernate resume) and WM_TIMECHANGE.
            let wake_app = app.handle().clone();
            let wake_prayer = prayer_state.clone();
            let wake_config = config_state.clone();
            let wake_scheduler = scheduler.clone();
            spawn_system_event_watcher(move |reason| {
                if let Some((updated_schedule, summary)) = wake_scheduler.handle_system_event(
                    reason,
                    Utc::now(),
                    &wake_prayer,
                    &wake_config,
                ) {
                    if summary.date_rolled_over {
                        let _ = wake_app.emit(EVENT_PRAYER_SCHEDULE_UPDATED, &updated_schedule);
                    }
                    let _ = wake_app.emit(EVENT_SCHEDULER_RECALCULATED, &summary);
                }

                // On sleep/hibernate resume, run one-shot GPS check in case user changed city.
                if reason == SystemWakeEvent::PowerResume {
                    spawn_one_shot_auto_gps(
                        wake_app.clone(),
                        wake_prayer.clone(),
                        wake_config.clone(),
                        wake_scheduler.clone(),
                    );
                }
            });

            if let Some(main_window) = app.get_webview_window("main") {
                configure_notch_window(&main_window)
                    .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;
                // Start in collapsed mode with click-through enabled.
                apply_click_through(&main_window, true)
                    .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;
                spawn_hover_watcher(main_window, notch_state.clone());
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_window_diagnostics,
            reposition_notch_top_center,
            get_notch_state,
            set_notch_mode,
            set_click_through,
            get_prayer_times,
            update_prayer_schedule,
            get_active_prayer_schedule,
            get_app_config,
            save_app_config,
            reset_app_config,
            get_next_prayer_target,
            reschedule_prayer_timer,
            handle_system_wake_or_time_change,
            detect_and_apply_gps_location
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

#[cfg(test)]
mod tests {
    #[test]
    fn tauri_conf_enforces_floating_notch_window_flags() {
        let raw = include_str!("../tauri.conf.json");
        let parsed: serde_json::Value =
            serde_json::from_str(raw).expect("tauri.conf.json must be valid JSON");
        let win = &parsed["app"]["windows"][0];

        assert_eq!(win["label"], "main");
        assert_eq!(win["decorations"], false);
        assert_eq!(win["transparent"], true);
        assert_eq!(win["alwaysOnTop"], true);
        assert_eq!(win["skipTaskbar"], true);
        assert_eq!(win["resizable"], false);
        assert_eq!(win["shadow"], false);
        assert_eq!(win["focus"], false);
    }
}
