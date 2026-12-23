import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

export type CalculationMethod = "kemenag_ri";

export type LocationSource =
  | "gps"
  | "manual"
  | "ip_geolocation"
  | "cache"
  | "unknown";

export interface PrayerAdjustments {
  subuh?: number;
  syuruq?: number;
  dzuhur?: number;
  ashar?: number;
  maghrib?: number;
  isya?: number;
}

export interface GpsFix {
  latitude: number;
  longitude: number;
  accuracy_meters?: number;
  source: LocationSource;
  region_label?: string;
  utc_offset_minutes?: number;
}

export interface PrayerQueryRequest {
  gps: GpsFix;
  date?: string;
  method?: CalculationMethod;
  adjustments?: PrayerAdjustments;
}

export interface PrayerTimeEntry {
  name: string;
  local_time: string;
  rfc3339: string;
  unix_timestamp: number;
}

export interface FivePrayerTimes {
  subuh: PrayerTimeEntry;
  syuruq: PrayerTimeEntry;
  dzuhur: PrayerTimeEntry;
  ashar: PrayerTimeEntry;
  maghrib: PrayerTimeEntry;
  isya: PrayerTimeEntry;
}

export interface DailyPrayerSchedule {
  date: string;
  method: CalculationMethod;
  region_zone: string;
  region_label: string | null;
  utc_offset_minutes: number;
  latitude: number;
  longitude: number;
  source: LocationSource;
  prayers: FivePrayerTimes;
  validated: boolean;
}

export const EVENT_PRAYER_SCHEDULE_UPDATED = "prayer:schedule-updated";

export function getPrayerTimes(
  request: PrayerQueryRequest,
): Promise<DailyPrayerSchedule> {
  return invoke<DailyPrayerSchedule>("get_prayer_times", { request });
}

export function updatePrayerScheduleFromGps(
  request: PrayerQueryRequest,
): Promise<DailyPrayerSchedule> {
  return invoke<DailyPrayerSchedule>("update_prayer_schedule", { request });
}

export function getActivePrayerSchedule(): Promise<DailyPrayerSchedule | null> {
  return invoke<DailyPrayerSchedule | null>("get_active_prayer_schedule");
}

export function detectAndApplyGpsLocation(): Promise<DailyPrayerSchedule> {
  return invoke<DailyPrayerSchedule>("detect_and_apply_gps_location");
}

export function onPrayerScheduleUpdated(
  handler: (schedule: DailyPrayerSchedule) => void,
): Promise<UnlistenFn> {
  return listen<DailyPrayerSchedule>(EVENT_PRAYER_SCHEDULE_UPDATED, (event) => {
    handler(event.payload);
  });
}
