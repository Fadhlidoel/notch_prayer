import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

export type PrayerName = "subuh" | "dzuhur" | "ashar" | "maghrib" | "isya";

export type ReminderKind = "pre_azan" | "azan";

export interface ScheduledTarget {
  prayer: PrayerName;
  prayer_label: string;
  kind: ReminderKind;
  trigger_at_unix: number;
  trigger_at_rfc3339: string;
  prayer_time_local: string;
  prayer_time_rfc3339: string;
  prayer_time_unix: number;
  pre_azan_minutes: number;
}

export interface ReminderEventPayload {
  target: ScheduledTarget;
  fired_at_unix: number;
  azan_sound_enabled: boolean;
  next_snapshot: SchedulerSnapshot;
}

export interface SchedulerSnapshot {
  next_target: ScheduledTarget | null;
  seconds_until_trigger: number | null;
}

export type SystemWakeEvent = "power_resume" | "time_or_timezone_changed";

export interface RecalculationSummary {
  reason: SystemWakeEvent;
  date_rolled_over: boolean;
  schedule_date: string;
  snapshot: SchedulerSnapshot;
}

export const EVENT_PRAYER_REMINDER_TRIGGERED = "prayer:reminder-triggered";
export const EVENT_SCHEDULER_RECALCULATED = "prayer:scheduler-recalculated";

export function getNextPrayerTarget(): Promise<SchedulerSnapshot> {
  return invoke<SchedulerSnapshot>("get_next_prayer_target");
}

export function reschedulePrayerTimer(): Promise<SchedulerSnapshot> {
  return invoke<SchedulerSnapshot>("reschedule_prayer_timer");
}

export function handleSystemWakeOrTimeChange(
  reason: SystemWakeEvent,
): Promise<RecalculationSummary | null> {
  return invoke<RecalculationSummary | null>(
    "handle_system_wake_or_time_change",
    { reason },
  );
}

export function onPrayerReminderTriggered(
  handler: (payload: ReminderEventPayload) => void,
): Promise<UnlistenFn> {
  return listen<ReminderEventPayload>(
    EVENT_PRAYER_REMINDER_TRIGGERED,
    (event) => {
      handler(event.payload);
    },
  );
}

export function onSchedulerRecalculated(
  handler: (summary: RecalculationSummary) => void,
): Promise<UnlistenFn> {
  return listen<RecalculationSummary>(
    EVENT_SCHEDULER_RECALCULATED,
    (event) => {
      handler(event.payload);
    },
  );
}
