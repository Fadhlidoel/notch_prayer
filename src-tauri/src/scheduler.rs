use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::{DateTime, FixedOffset, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use tokio::sync::Notify;

use crate::config::{AppConfig, SharedConfigState};
use crate::prayer::{
    calculate_validated_schedule, DailyPrayerSchedule, GpsFix, LocationSource, PrayerAdjustments,
    PrayerQueryRequest, PrayerTimeEntry, SharedPrayerState,
};
use crate::system_events::SystemWakeEvent;

pub const EVENT_PRAYER_REMINDER_TRIGGERED: &str = "prayer:reminder-triggered";
pub const EVENT_SCHEDULER_RECALCULATED: &str = "prayer:scheduler-recalculated";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrayerName {
    Subuh,
    Dzuhur,
    Ashar,
    Maghrib,
    Isya,
}

impl PrayerName {
    pub fn label(self) -> &'static str {
        match self {
            Self::Subuh => "Subuh",
            Self::Dzuhur => "Dzuhur",
            Self::Ashar => "Ashar",
            Self::Maghrib => "Maghrib",
            Self::Isya => "Isya",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReminderKind {
    PreAzan,
    Azan,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScheduledTarget {
    pub prayer: PrayerName,
    pub prayer_label: String,
    pub kind: ReminderKind,
    pub trigger_at_unix: i64,
    pub trigger_at_rfc3339: String,
    pub prayer_time_local: String,
    pub prayer_time_rfc3339: String,
    pub prayer_time_unix: i64,
    pub pre_azan_minutes: u16,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReminderEventPayload {
    pub target: ScheduledTarget,
    pub fired_at_unix: i64,
    pub azan_sound_enabled: bool,
    pub next_snapshot: SchedulerSnapshot,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SchedulerSnapshot {
    pub next_target: Option<ScheduledTarget>,
    pub seconds_until_trigger: Option<i64>,
}

fn format_unix_with_offset(unix_ts: i64, utc_offset_minutes: i32) -> String {
    let offset = FixedOffset::east_opt(utc_offset_minutes * 60)
        .unwrap_or_else(|| FixedOffset::east_opt(0).expect("UTC offset 0 is always valid"));
    DateTime::<Utc>::from_timestamp(unix_ts, 0)
        .map(|dt| dt.with_timezone(&offset).to_rfc3339())
        .unwrap_or_default()
}

fn push_schedule_candidates(
    out: &mut Vec<ScheduledTarget>,
    schedule: &DailyPrayerSchedule,
    pre_azan_minutes: u16,
) {
    let entries: [(PrayerName, &PrayerTimeEntry); 5] = [
        (PrayerName::Subuh, &schedule.prayers.subuh),
        (PrayerName::Dzuhur, &schedule.prayers.dzuhur),
        (PrayerName::Ashar, &schedule.prayers.ashar),
        (PrayerName::Maghrib, &schedule.prayers.maghrib),
        (PrayerName::Isya, &schedule.prayers.isya),
    ];

    let pre_secs = i64::from(pre_azan_minutes) * 60;
    for (prayer, entry) in entries {
        if pre_azan_minutes > 0 {
            let trigger_unix = entry.unix_timestamp - pre_secs;
            out.push(ScheduledTarget {
                prayer,
                prayer_label: prayer.label().to_string(),
                kind: ReminderKind::PreAzan,
                trigger_at_unix: trigger_unix,
                trigger_at_rfc3339: format_unix_with_offset(
                    trigger_unix,
                    schedule.utc_offset_minutes,
                ),
                prayer_time_local: entry.local_time.clone(),
                prayer_time_rfc3339: entry.rfc3339.clone(),
                prayer_time_unix: entry.unix_timestamp,
                pre_azan_minutes,
            });
        }

        out.push(ScheduledTarget {
            prayer,
            prayer_label: prayer.label().to_string(),
            kind: ReminderKind::Azan,
            trigger_at_unix: entry.unix_timestamp,
            trigger_at_rfc3339: entry.rfc3339.clone(),
            prayer_time_local: entry.local_time.clone(),
            prayer_time_rfc3339: entry.rfc3339.clone(),
            prayer_time_unix: entry.unix_timestamp,
            pre_azan_minutes,
        });
    }
}

/// Computes the single next scheduled reminder target (either pre-azan or azan)
/// strictly after `now_utc`, rolling over to `tomorrow` after Isya.
pub fn compute_next_target(
    now_utc: DateTime<Utc>,
    today: &DailyPrayerSchedule,
    tomorrow: Option<&DailyPrayerSchedule>,
    pre_azan_minutes: u16,
) -> Option<ScheduledTarget> {
    let mut candidates = Vec::with_capacity(20);
    push_schedule_candidates(&mut candidates, today, pre_azan_minutes);
    if let Some(next_day) = tomorrow {
        push_schedule_candidates(&mut candidates, next_day, pre_azan_minutes);
    }

    let now_unix = now_utc.timestamp();
    candidates
        .into_iter()
        .filter(|c| c.trigger_at_unix > now_unix)
        .min_by_key(|c| c.trigger_at_unix)
}

/// Computes tomorrow's validated Kemenag RI schedule from an existing GPS-verified schedule.
pub fn compute_next_day_schedule(
    today: &DailyPrayerSchedule,
    config: &AppConfig,
) -> Option<DailyPrayerSchedule> {
    let current_date = NaiveDate::parse_from_str(&today.date, "%Y-%m-%d").ok()?;
    let next_date = current_date.succ_opt()?;
    let req = PrayerQueryRequest {
        gps: GpsFix {
            latitude: today.latitude,
            longitude: today.longitude,
            accuracy_meters: None,
            source: LocationSource::Gps,
            region_label: today.region_label.clone(),
            utc_offset_minutes: Some(today.utc_offset_minutes),
        },
        date: Some(next_date.format("%Y-%m-%d").to_string()),
        method: today.method,
        adjustments: config.prayer_offsets,
    };
    calculate_validated_schedule(&req).ok()
}

/// Recomputes today's and tomorrow's validated Kemenag RI schedules for `now_utc`
/// using the existing verified GPS coordinates, handling midnight rollover and multi-day hibernate wake.
pub fn compute_schedules_for_instant(
    now_utc: DateTime<Utc>,
    reference_gps_schedule: &DailyPrayerSchedule,
    config: &AppConfig,
) -> Option<(DailyPrayerSchedule, DailyPrayerSchedule)> {
    let offset = FixedOffset::east_opt(reference_gps_schedule.utc_offset_minutes * 60)?;
    let local_today = now_utc.with_timezone(&offset).date_naive();
    let local_tomorrow = local_today.succ_opt()?;

    let build_for_date = |date: NaiveDate| -> Option<DailyPrayerSchedule> {
        let req = PrayerQueryRequest {
            gps: GpsFix {
                latitude: reference_gps_schedule.latitude,
                longitude: reference_gps_schedule.longitude,
                accuracy_meters: None,
                source: LocationSource::Gps,
                region_label: reference_gps_schedule.region_label.clone(),
                utc_offset_minutes: Some(reference_gps_schedule.utc_offset_minutes),
            },
            date: Some(date.format("%Y-%m-%d").to_string()),
            method: reference_gps_schedule.method,
            adjustments: config.prayer_offsets,
        };
        calculate_validated_schedule(&req).ok()
    };

    let today = if reference_gps_schedule.date == local_today.format("%Y-%m-%d").to_string() {
        reference_gps_schedule.clone()
    } else {
        build_for_date(local_today)?
    };
    let tomorrow = build_for_date(local_tomorrow)?;
    Some((today, tomorrow))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecalculationSummary {
    pub reason: SystemWakeEvent,
    pub date_rolled_over: bool,
    pub schedule_date: String,
    pub snapshot: SchedulerSnapshot,
}

#[derive(Debug)]
struct ArmedTimer {
    target: ScheduledTarget,
    delay: Duration,
    azan_sound_enabled: bool,
    /// When set, after firing this override does not auto-recompute from schedules.
    one_shot_override: bool,
}

#[derive(Debug, Default)]
struct SchedulerInner {
    today: Option<DailyPrayerSchedule>,
    tomorrow: Option<DailyPrayerSchedule>,
    prayer_offsets: PrayerAdjustments,
    pre_azan_minutes: u16,
    azan_sound_enabled: bool,
    armed: Option<ArmedTimer>,
    shutdown: bool,
}

/// Power-efficient one-shot async scheduler.
/// Sleeps on a single `tokio::time::sleep` until the exact next target timestamp
/// (or until woken by a reschedule notification). Never runs a per-second polling loop.
pub struct PrayerScheduler {
    inner: Arc<Mutex<SchedulerInner>>,
    notify: Arc<Notify>,
}

impl PrayerScheduler {
    /// Spawns the background one-shot timer task using the provided emitter callback.
    pub fn spawn<F>(emit_fn: F) -> Self
    where
        F: Fn(ReminderEventPayload) + Send + Sync + 'static,
    {
        let inner = Arc::new(Mutex::new(SchedulerInner::default()));
        let notify = Arc::new(Notify::new());

        let loop_inner = Arc::clone(&inner);
        let loop_notify = Arc::clone(&notify);
        let emitter = Arc::new(emit_fn);

        tauri::async_runtime::spawn(run_one_shot_loop(loop_inner, loop_notify, emitter));

        Self { inner, notify }
    }

    /// Spawns on the current Tokio runtime (used in unit tests without a Tauri runtime).
    #[cfg(test)]
    pub fn spawn_on_current_tokio<F>(emit_fn: F) -> Self
    where
        F: Fn(ReminderEventPayload) + Send + Sync + 'static,
    {
        let inner = Arc::new(Mutex::new(SchedulerInner::default()));
        let notify = Arc::new(Notify::new());

        let loop_inner = Arc::clone(&inner);
        let loop_notify = Arc::clone(&notify);
        let emitter = Arc::new(emit_fn);

        tokio::spawn(run_one_shot_loop(loop_inner, loop_notify, emitter));

        Self { inner, notify }
    }

    /// Arms or re-arms the single one-shot timer for the next upcoming prayer/pre-azan target
    /// at the given `now_utc` instant, automatically rolling over dates if needed.
    pub fn reschedule_at(
        &self,
        now_utc: DateTime<Utc>,
        reference_schedule: DailyPrayerSchedule,
        config: &AppConfig,
    ) -> (DailyPrayerSchedule, SchedulerSnapshot) {
        let (today, tomorrow) =
            match compute_schedules_for_instant(now_utc, &reference_schedule, config) {
                Some((t, tm)) => (t, Some(tm)),
                None => {
                    let tm = compute_next_day_schedule(&reference_schedule, config);
                    (reference_schedule, tm)
                }
            };

        let next_target = compute_next_target(
            now_utc,
            &today,
            tomorrow.as_ref(),
            config.pre_azan_reminder_minutes,
        );

        let snapshot = {
            let mut guard = self.inner.lock().expect("scheduler lock poisoned");
            guard.today = Some(today.clone());
            guard.tomorrow = tomorrow;
            guard.prayer_offsets = config.prayer_offsets;
            guard.pre_azan_minutes = config.pre_azan_reminder_minutes;
            guard.azan_sound_enabled = config.azan_sound_enabled;

            match next_target {
                Some(target) => {
                    let secs = (target.trigger_at_unix - now_utc.timestamp()).max(0);
                    guard.armed = Some(ArmedTimer {
                        target: target.clone(),
                        delay: Duration::from_secs(secs as u64),
                        azan_sound_enabled: config.azan_sound_enabled,
                        one_shot_override: false,
                    });
                    SchedulerSnapshot {
                        next_target: Some(target),
                        seconds_until_trigger: Some(secs),
                    }
                }
                None => {
                    guard.armed = None;
                    SchedulerSnapshot {
                        next_target: None,
                        seconds_until_trigger: None,
                    }
                }
            }
        };

        self.notify.notify_one();
        (today, snapshot)
    }

    /// Arms or re-arms the single one-shot timer for the next upcoming prayer/pre-azan target.
    pub fn reschedule_with_schedule(
        &self,
        today: DailyPrayerSchedule,
        config: &AppConfig,
    ) -> SchedulerSnapshot {
        let (_, snapshot) = self.reschedule_at(Utc::now(), today, config);
        snapshot
    }

    /// Handles Windows sleep/hibernate resume or system clock/timezone change:
    /// recomputes today's/tomorrow's GPS-verified schedule if the date rolled over,
    /// updates `PrayerScheduleStore`, and re-arms the single one-shot timer without drift.
    pub fn handle_system_event(
        &self,
        reason: SystemWakeEvent,
        now_utc: DateTime<Utc>,
        prayer_store: &SharedPrayerState,
        config_store: &SharedConfigState,
    ) -> Option<(DailyPrayerSchedule, RecalculationSummary)> {
        let previous = prayer_store.lock().ok()?.active()?;
        let config = config_store.lock().ok()?.get();
        let previous_date = previous.date.clone();

        let (updated_today, snapshot) = self.reschedule_at(now_utc, previous, &config);
        let date_rolled_over = updated_today.date != previous_date;

        if date_rolled_over {
            if let Ok(mut guard) = prayer_store.lock() {
                let req = PrayerQueryRequest {
                    gps: GpsFix {
                        latitude: updated_today.latitude,
                        longitude: updated_today.longitude,
                        accuracy_meters: None,
                        source: LocationSource::Gps,
                        region_label: updated_today.region_label.clone(),
                        utc_offset_minutes: Some(updated_today.utc_offset_minutes),
                    },
                    date: Some(updated_today.date.clone()),
                    method: updated_today.method,
                    adjustments: config.prayer_offsets,
                };
                let _ = guard.update_from_gps(&req);
            }
        }

        let summary = RecalculationSummary {
            reason,
            date_rolled_over,
            schedule_date: updated_today.date.clone(),
            snapshot,
        };
        Some((updated_today, summary))
    }

    /// Arms a one-shot timer override for testing/verification with an explicit duration.
    pub fn arm_override(
        &self,
        target: ScheduledTarget,
        delay: Duration,
        azan_sound_enabled: bool,
    ) -> SchedulerSnapshot {
        let secs = delay.as_secs() as i64;
        {
            let mut guard = self.inner.lock().expect("scheduler lock poisoned");
            guard.armed = Some(ArmedTimer {
                target: target.clone(),
                delay,
                azan_sound_enabled,
                one_shot_override: true,
            });
        }
        self.notify.notify_one();
        SchedulerSnapshot {
            next_target: Some(target),
            seconds_until_trigger: Some(secs),
        }
    }

    pub fn snapshot(&self) -> SchedulerSnapshot {
        let now_unix = Utc::now().timestamp();
        let guard = self.inner.lock().expect("scheduler lock poisoned");
        match &guard.armed {
            Some(armed) => {
                let remaining = (armed.target.trigger_at_unix - now_unix).max(0);
                SchedulerSnapshot {
                    next_target: Some(armed.target.clone()),
                    seconds_until_trigger: Some(remaining),
                }
            }
            None => SchedulerSnapshot {
                next_target: None,
                seconds_until_trigger: None,
            },
        }
    }

    pub fn shutdown(&self) {
        if let Ok(mut guard) = self.inner.lock() {
            guard.shutdown = true;
            guard.armed = None;
        }
        self.notify.notify_one();
    }
}

impl Drop for PrayerScheduler {
    fn drop(&mut self) {
        self.shutdown();
    }
}

async fn run_one_shot_loop<F>(
    inner: Arc<Mutex<SchedulerInner>>,
    notify: Arc<Notify>,
    emitter: Arc<F>,
) where
    F: Fn(ReminderEventPayload) + Send + Sync + 'static,
{
    loop {
        let next_job = {
            let guard = match inner.lock() {
                Ok(g) => g,
                Err(_) => return,
            };
            if guard.shutdown {
                return;
            }
            guard.armed.as_ref().map(|a| {
                (
                    a.target.clone(),
                    a.delay,
                    a.azan_sound_enabled,
                    a.one_shot_override,
                )
            })
        };

        let Some((target, delay, azan_sound_enabled, is_override)) = next_job else {
            // Idle: sleep indefinitely until woken by a schedule update.
            notify.notified().await;
            continue;
        };

        let sleep = tokio::time::sleep(delay);
        tokio::pin!(sleep);

        tokio::select! {
            _ = &mut sleep => {
                let fired_at_unix = Utc::now().timestamp();

                // Advance to the next single one-shot target BEFORE emitting so
                // `payload.next_snapshot` and `scheduler.snapshot()` are immediately up to date.
                let next_snapshot = {
                    let mut guard = match inner.lock() {
                        Ok(g) => g,
                        Err(_) => return,
                    };
                    if guard.shutdown {
                        return;
                    }
                    if is_override {
                        guard.armed = None;
                        SchedulerSnapshot {
                            next_target: None,
                            seconds_until_trigger: None,
                        }
                    } else if let Some(today) = guard.today.clone() {
                        let next_now = DateTime::<Utc>::from_timestamp(
                            fired_at_unix.max(target.trigger_at_unix),
                            0,
                        )
                        .unwrap_or_else(Utc::now);

                        // If we crossed midnight (e.g. after Isya -> Subuh next day),
                        // advance `today` -> `tomorrow` and compute the following day.
                        let offset = FixedOffset::east_opt(today.utc_offset_minutes * 60)
                            .unwrap_or_else(|| FixedOffset::east_opt(0).unwrap());
                        let current_local_date = next_now
                            .with_timezone(&offset)
                            .date_naive()
                            .format("%Y-%m-%d")
                            .to_string();

                        if today.date != current_local_date {
                            let cfg = AppConfig {
                                latitude: today.latitude,
                                longitude: today.longitude,
                                calculation_method: today.method,
                                prayer_offsets: guard.prayer_offsets,
                                pre_azan_reminder_minutes: guard.pre_azan_minutes,
                                azan_sound_enabled: guard.azan_sound_enabled,
                                ..AppConfig::default()
                            };
                            if let Some((new_today, new_tomorrow)) =
                                compute_schedules_for_instant(next_now, &today, &cfg)
                            {
                                guard.today = Some(new_today);
                                guard.tomorrow = Some(new_tomorrow);
                            }
                        }

                        let active_today = guard.today.as_ref().unwrap_or(&today);
                        let next_target = compute_next_target(
                            next_now,
                            active_today,
                            guard.tomorrow.as_ref(),
                            guard.pre_azan_minutes,
                        );
                        match next_target {
                            Some(next) => {
                                let secs = (next.trigger_at_unix - Utc::now().timestamp()).max(0);
                                guard.armed = Some(ArmedTimer {
                                    target: next.clone(),
                                    delay: Duration::from_secs(secs as u64),
                                    azan_sound_enabled: guard.azan_sound_enabled,
                                    one_shot_override: false,
                                });
                                SchedulerSnapshot {
                                    next_target: Some(next),
                                    seconds_until_trigger: Some(secs),
                                }
                            }
                            None => {
                                guard.armed = None;
                                SchedulerSnapshot {
                                    next_target: None,
                                    seconds_until_trigger: None,
                                }
                            }
                        }
                    } else {
                        guard.armed = None;
                        SchedulerSnapshot {
                            next_target: None,
                            seconds_until_trigger: None,
                        }
                    }
                };

                emitter(ReminderEventPayload {
                    target: target.clone(),
                    fired_at_unix,
                    azan_sound_enabled,
                    next_snapshot,
                });
            }
            _ = notify.notified() => {
                // Woken early by reschedule or shutdown; loop re-reads the updated target.
                continue;
            }
        }
    }
}

pub type SharedSchedulerState = Arc<PrayerScheduler>;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prayer::{CalculationMethod, PrayerAdjustments};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::sync::mpsc;

    fn jakarta_schedule(date: &str) -> DailyPrayerSchedule {
        calculate_validated_schedule(&PrayerQueryRequest {
            gps: GpsFix {
                latitude: -6.1754,
                longitude: 106.8272,
                accuracy_meters: Some(10.0),
                source: LocationSource::Gps,
                region_label: Some("Jakarta".to_string()),
                utc_offset_minutes: Some(420),
            },
            date: Some(date.to_string()),
            method: CalculationMethod::KemenagRi,
            adjustments: PrayerAdjustments::default(),
        })
        .expect("Jakarta schedule must succeed")
    }

    #[test]
    fn selects_pre_azan_then_azan_then_rolls_over_after_isya() {
        let today = jakarta_schedule("2026-03-21");
        let tomorrow = jakarta_schedule("2026-03-22");
        let offset = FixedOffset::east_opt(7 * 3600).unwrap();

        // 1) Morning before Dzuhur pre-azan (10:00 WIB) -> Dzuhur PreAzan (10 min before Dzuhur)
        let morning = NaiveDate::from_ymd_opt(2026, 3, 21)
            .unwrap()
            .and_hms_opt(10, 0, 0)
            .unwrap()
            .and_local_timezone(offset)
            .unwrap()
            .with_timezone(&Utc);
        let next = compute_next_target(morning, &today, Some(&tomorrow), 10)
            .expect("must find next target");
        assert_eq!(next.prayer, PrayerName::Dzuhur);
        assert_eq!(next.kind, ReminderKind::PreAzan);
        assert_eq!(
            next.trigger_at_unix,
            today.prayers.dzuhur.unix_timestamp - 600
        );

        // 2) Right after Dzuhur PreAzan fires -> Dzuhur Azan
        let after_pre = DateTime::<Utc>::from_timestamp(next.trigger_at_unix, 0).unwrap();
        let next_azan = compute_next_target(after_pre, &today, Some(&tomorrow), 10)
            .expect("must find Dzuhur Azan");
        assert_eq!(next_azan.prayer, PrayerName::Dzuhur);
        assert_eq!(next_azan.kind, ReminderKind::Azan);
        assert_eq!(next_azan.trigger_at_unix, today.prayers.dzuhur.unix_timestamp);

        // 3) Late night after Isya (22:30 WIB) -> Tomorrow Subuh PreAzan
        let night = NaiveDate::from_ymd_opt(2026, 3, 21)
            .unwrap()
            .and_hms_opt(22, 30, 0)
            .unwrap()
            .and_local_timezone(offset)
            .unwrap()
            .with_timezone(&Utc);
        let next_day = compute_next_target(night, &today, Some(&tomorrow), 10)
            .expect("must roll over to tomorrow Subuh");
        assert_eq!(next_day.prayer, PrayerName::Subuh);
        assert_eq!(next_day.kind, ReminderKind::PreAzan);
        assert_eq!(
            next_day.trigger_at_unix,
            tomorrow.prayers.subuh.unix_timestamp - 600
        );
    }

    #[tokio::test]
    async fn one_shot_timer_fires_exactly_once_on_time_without_polling() {
        let (tx, mut rx) = mpsc::unbounded_channel::<ReminderEventPayload>();
        let fire_count = Arc::new(AtomicUsize::new(0));
        let fire_count_clone = Arc::clone(&fire_count);

        let scheduler = PrayerScheduler::spawn_on_current_tokio(move |payload| {
            fire_count_clone.fetch_add(1, Ordering::SeqCst);
            let _ = tx.send(payload);
        });

        let target = ScheduledTarget {
            prayer: PrayerName::Maghrib,
            prayer_label: "Maghrib".to_string(),
            kind: ReminderKind::Azan,
            trigger_at_unix: Utc::now().timestamp() + 1,
            trigger_at_rfc3339: Utc::now().to_rfc3339(),
            prayer_time_local: "18:04".to_string(),
            prayer_time_rfc3339: Utc::now().to_rfc3339(),
            prayer_time_unix: Utc::now().timestamp() + 1,
            pre_azan_minutes: 10,
        };

        let start = tokio::time::Instant::now();
        scheduler.arm_override(target.clone(), Duration::from_millis(80), true);

        let payload = tokio::time::timeout(Duration::from_millis(500), rx.recv())
            .await
            .expect("one-shot timer must fire within timeout")
            .expect("channel must deliver payload");

        let elapsed = start.elapsed();
        assert!(
            elapsed >= Duration::from_millis(65),
            "timer fired too early: {elapsed:?}"
        );
        assert_eq!(payload.target.prayer, PrayerName::Maghrib);
        assert_eq!(payload.target.kind, ReminderKind::Azan);
        assert!(payload.azan_sound_enabled);

        // Confirm it was a one-shot timer (no repeat firing).
        tokio::time::sleep(Duration::from_millis(120)).await;
        assert_eq!(fire_count.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn rescheduling_cancels_previous_one_shot_timer() {
        let (tx, mut rx) = mpsc::unbounded_channel::<ReminderEventPayload>();
        let scheduler = PrayerScheduler::spawn_on_current_tokio(move |payload| {
            let _ = tx.send(payload);
        });

        let first = ScheduledTarget {
            prayer: PrayerName::Ashar,
            prayer_label: "Ashar".to_string(),
            kind: ReminderKind::PreAzan,
            trigger_at_unix: Utc::now().timestamp() + 10,
            trigger_at_rfc3339: Utc::now().to_rfc3339(),
            prayer_time_local: "15:14".to_string(),
            prayer_time_rfc3339: Utc::now().to_rfc3339(),
            prayer_time_unix: Utc::now().timestamp() + 10,
            pre_azan_minutes: 10,
        };
        let second = ScheduledTarget {
            prayer: PrayerName::Isya,
            prayer_label: "Isya".to_string(),
            kind: ReminderKind::Azan,
            trigger_at_unix: Utc::now().timestamp() + 1,
            trigger_at_rfc3339: Utc::now().to_rfc3339(),
            prayer_time_local: "19:13".to_string(),
            prayer_time_rfc3339: Utc::now().to_rfc3339(),
            prayer_time_unix: Utc::now().timestamp() + 1,
            pre_azan_minutes: 10,
        };

        scheduler.arm_override(first, Duration::from_secs(5), true);
        scheduler.arm_override(second, Duration::from_millis(60), false);

        let payload = tokio::time::timeout(Duration::from_millis(500), rx.recv())
            .await
            .expect("rescheduled timer must fire promptly")
            .expect("payload expected");

        assert_eq!(payload.target.prayer, PrayerName::Isya);
        assert!(!payload.azan_sound_enabled);
    }

    #[tokio::test]
    async fn recalculates_after_sleep_wake_across_midnight_without_getting_stuck() {
        use crate::config::ConfigStore;
        use crate::prayer::PrayerScheduleStore;

        let temp_cfg_path = std::env::temp_dir()
            .join("notch_prayer_p2_04_wake_test")
            .join("config.json");
        let cfg_store: SharedConfigState =
            Arc::new(Mutex::new(ConfigStore::load_or_init(temp_cfg_path.clone())));

        let prayer_store: SharedPrayerState = Arc::new(Mutex::new(PrayerScheduleStore::new()));
        let req_day1 = PrayerQueryRequest {
            gps: GpsFix {
                latitude: -6.1754,
                longitude: 106.8272,
                accuracy_meters: Some(10.0),
                source: LocationSource::Gps,
                region_label: Some("Jakarta".to_string()),
                utc_offset_minutes: Some(420),
            },
            date: Some("2026-03-21".to_string()),
            method: CalculationMethod::KemenagRi,
            adjustments: PrayerAdjustments::default(),
        };
        let day1 = prayer_store
            .lock()
            .unwrap()
            .update_from_gps(&req_day1)
            .expect("day1 GPS update must succeed");

        let scheduler = PrayerScheduler::spawn_on_current_tokio(|_| {});
        let offset = FixedOffset::east_opt(7 * 3600).unwrap();

        // Armed on 2026-03-21 at 21:00 WIB (after Isya -> targeting 2026-03-22 Subuh PreAzan).
        let night_day1 = NaiveDate::from_ymd_opt(2026, 3, 21)
            .unwrap()
            .and_hms_opt(21, 0, 0)
            .unwrap()
            .and_local_timezone(offset)
            .unwrap()
            .with_timezone(&Utc);
        let (_, before_sleep) =
            scheduler.reschedule_at(night_day1, day1, &cfg_store.lock().unwrap().get());
        assert_eq!(
            before_sleep.next_target.as_ref().unwrap().prayer,
            PrayerName::Subuh
        );

        // Laptop sleeps across midnight and wakes up on 2026-03-22 at 13:00 WIB (after Dzuhur).
        let wake_day2 = NaiveDate::from_ymd_opt(2026, 3, 22)
            .unwrap()
            .and_hms_opt(13, 0, 0)
            .unwrap()
            .and_local_timezone(offset)
            .unwrap()
            .with_timezone(&Utc);
        let (updated_schedule, summary) = scheduler
            .handle_system_event(
                SystemWakeEvent::PowerResume,
                wake_day2,
                &prayer_store,
                &cfg_store,
            )
            .expect("wake recalculation must succeed");

        assert!(summary.date_rolled_over);
        assert_eq!(summary.schedule_date, "2026-03-22");
        assert_eq!(updated_schedule.date, "2026-03-22");
        assert_eq!(
            prayer_store.lock().unwrap().active().unwrap().date,
            "2026-03-22"
        );
        // Must skip missed Subuh & Dzuhur and target Ashar PreAzan cleanly.
        let next = summary
            .snapshot
            .next_target
            .expect("must have next target after wake");
        assert_eq!(next.prayer, PrayerName::Ashar);
        assert_eq!(next.kind, ReminderKind::PreAzan);

        if let Some(parent) = temp_cfg_path.parent() {
            let _ = std::fs::remove_dir_all(parent);
        }
    }

    #[tokio::test]
    async fn firing_isya_azan_advances_snapshot_to_next_day_subuh_before_emitting() {
        let (tx, mut rx) = mpsc::unbounded_channel::<ReminderEventPayload>();
        let scheduler = PrayerScheduler::spawn_on_current_tokio(move |payload| {
            let _ = tx.send(payload);
        });

        let offset = FixedOffset::east_opt(7 * 3600).unwrap();
        let local_today = Utc::now().with_timezone(&offset).date_naive();
        let local_tomorrow = local_today.succ_opt().unwrap();
        let today = jakarta_schedule(&local_today.format("%Y-%m-%d").to_string());
        let tomorrow = jakarta_schedule(&local_tomorrow.format("%Y-%m-%d").to_string());

        let isya_target = ScheduledTarget {
            prayer: PrayerName::Isya,
            prayer_label: "Isya".to_string(),
            kind: ReminderKind::Azan,
            trigger_at_unix: today.prayers.isya.unix_timestamp,
            trigger_at_rfc3339: today.prayers.isya.rfc3339.clone(),
            prayer_time_local: today.prayers.isya.local_time.clone(),
            prayer_time_rfc3339: today.prayers.isya.rfc3339.clone(),
            prayer_time_unix: today.prayers.isya.unix_timestamp,
            pre_azan_minutes: 10,
        };

        {
            let mut guard = scheduler.inner.lock().unwrap();
            guard.today = Some(today);
            guard.tomorrow = Some(tomorrow.clone());
            guard.pre_azan_minutes = 10;
            guard.azan_sound_enabled = true;
            guard.armed = Some(ArmedTimer {
                target: isya_target,
                delay: Duration::from_millis(50),
                azan_sound_enabled: true,
                one_shot_override: false,
            });
        }
        scheduler.notify.notify_one();

        let payload = tokio::time::timeout(Duration::from_millis(500), rx.recv())
            .await
            .expect("Isya azan timer must fire promptly")
            .expect("payload expected");

        assert_eq!(payload.target.prayer, PrayerName::Isya);
        assert_eq!(payload.target.kind, ReminderKind::Azan);

        let next_from_payload = payload
            .next_snapshot
            .next_target
            .expect("payload.next_snapshot must already point to tomorrow Subuh");
        assert_eq!(next_from_payload.prayer, PrayerName::Subuh);
        assert_eq!(next_from_payload.kind, ReminderKind::PreAzan);
        assert_eq!(
            next_from_payload.prayer_time_unix,
            tomorrow.prayers.subuh.unix_timestamp
        );

        let live_snapshot = scheduler.snapshot();
        assert_eq!(
            live_snapshot.next_target.as_ref().map(|t| t.prayer),
            Some(PrayerName::Subuh)
        );
        assert!(
            live_snapshot.seconds_until_trigger.unwrap_or(0) > 0,
            "countdown to tomorrow Subuh must be strictly positive"
        );
    }
}
