import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type { CalculationMethod, PrayerAdjustments } from "./prayerTimes";

export interface AppConfig {
  city_name: string;
  latitude: number;
  longitude: number;
  calculation_method: CalculationMethod;
  prayer_offsets: PrayerAdjustments;
  pre_azan_reminder_minutes: number;
  azan_sound_enabled: boolean;
  autostart_enabled: boolean;
}

export const EVENT_CONFIG_UPDATED = "config:updated";

export function getAppConfig(): Promise<AppConfig> {
  return invoke<AppConfig>("get_app_config");
}

export function saveAppConfig(config: AppConfig): Promise<AppConfig> {
  return invoke<AppConfig>("save_app_config", { config });
}

export function resetAppConfig(): Promise<AppConfig> {
  return invoke<AppConfig>("reset_app_config");
}

export function onAppConfigUpdated(
  handler: (config: AppConfig) => void,
): Promise<UnlistenFn> {
  return listen<AppConfig>(EVENT_CONFIG_UPDATED, (event) => {
    handler(event.payload);
  });
}
