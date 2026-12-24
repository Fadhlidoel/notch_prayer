import { listen } from "@tauri-apps/api/event";
import {
  getAppConfig,
  onAppConfigUpdated,
  saveAppConfig,
  type AppConfig,
} from "./appConfig";
import { playTingNingChime, stopAzanAudio } from "./azanAudio";
import { renderIcon } from "./icons";
import {
  getNotchState,
  onInteractionChanged,
  setNotchMode,
  type NotchMode,
  type NotchStateSnapshot,
} from "./notchController";
import {
  getNextPrayerTarget,
  onPrayerReminderTriggered,
  onSchedulerRecalculated,
  type PrayerName,
  type ReminderEventPayload,
  type SchedulerSnapshot,
} from "./prayerScheduler";
import {
  detectAndApplyGpsLocation,
  getActivePrayerSchedule,
  onPrayerScheduleUpdated,
  updatePrayerScheduleFromGps,
  type DailyPrayerSchedule,
} from "./prayerTimes";

const PRAYER_ORDER: PrayerName[] = ["subuh", "dzuhur", "ashar", "maghrib", "isya"];
const EVENT_TRAY_OPEN_SETTINGS = "tray:open-settings";

let currentMode: NotchMode = "collapsed";
let isSettingsOpen = false;
let isApproachingPrayer = false;

let appConfig: AppConfig | null = null;
let activeSchedule: DailyPrayerSchedule | null = null;
let schedulerSnapshot: SchedulerSnapshot = {
  next_target: null,
  seconds_until_trigger: null,
};
let activeAlert: ReminderEventPayload | null = null;
let countdownTimerId: number | null = null;
let renderedUpcomingKey: PrayerName | null = null;
let renderedUpcomingUnix: number | null = null;

function formatCountdown(totalSeconds: number): string {
  const clamped = Math.max(0, Math.floor(totalSeconds));
  const hours = Math.floor(clamped / 3600);
  const minutes = Math.floor((clamped % 3600) / 60);
  const seconds = clamped % 60;
  return [hours, minutes, seconds]
    .map((v) => String(v).padStart(2, "0"))
    .join(":");
}

function computeIsApproaching(snapshot: SchedulerSnapshot): boolean {
  const target = snapshot.next_target;
  const remaining = snapshot.seconds_until_trigger;
  if (!target || remaining === null || target.pre_azan_minutes <= 0) {
    return false;
  }
  return target.kind === "azan" && remaining <= target.pre_azan_minutes * 60;
}

function applyApproachingState(approaching: boolean): void {
  isApproachingPrayer = approaching;
  const root = document.querySelector<HTMLElement>("#notch-root");
  if (root) {
    root.dataset.approaching = String(isApproachingPrayer);
  }
}

function renderSoundButton(): void {
  const btn = document.querySelector<HTMLButtonElement>("#btn-sound-toggle");
  const muteBtn = document.querySelector<HTMLButtonElement>("#btn-alert-mute");
  const enabled = appConfig?.azan_sound_enabled ?? true;

  if (btn) {
    btn.innerHTML = renderIcon(enabled ? "bell" : "bellOff");
    btn.setAttribute("aria-pressed", String(enabled));
    btn.setAttribute(
      "aria-label",
      enabled ? "Matikan suara pengingat azan" : "Aktifkan suara pengingat azan",
    );
  }
  if (muteBtn) {
    muteBtn.textContent = enabled ? "Bisukan" : "Suara Mati";
    muteBtn.disabled = !enabled;
  }
}

function setScheduleViewState(
  state: "loading" | "ready" | "empty" | "error",
  message?: string,
): void {
  const stateBox = document.querySelector<HTMLElement>("#schedule-state");
  const stateText = document.querySelector<HTMLElement>("#schedule-state-text");
  const retryBtn = document.querySelector<HTMLButtonElement>("#btn-retry-schedule");
  const content = document.querySelector<HTMLElement>("#schedule-content");

  if (!stateBox || !stateText || !retryBtn || !content) {
    return;
  }

  if (state === "ready") {
    stateBox.hidden = true;
    content.hidden = false;
    return;
  }

  content.hidden = true;
  stateBox.hidden = false;
  stateText.textContent =
    message ??
    (state === "loading"
      ? "Memuat jadwal salat..."
      : state === "empty"
        ? "Menunggu jadwal berbasis GPS."
        : "Gagal memuat jadwal salat.");
  retryBtn.hidden = state === "loading";
}

function renderExpandedSchedule(): void {
  const locationEl = document.querySelector<HTMLElement>("#location-label");
  const nextNameEl = document.querySelector<HTMLElement>("#next-prayer-name");
  const nextTimeEl = document.querySelector<HTMLElement>("#next-prayer-time");
  const listEl = document.querySelector<HTMLElement>("#prayer-list");

  if (!activeSchedule) {
    return;
  }

  setScheduleViewState("ready");

  if (locationEl) {
    const city =
      activeSchedule.region_label ?? appConfig?.city_name ?? "Lokasi GPS";
    locationEl.textContent = `${city} · ${activeSchedule.region_zone}`;
  }

  const nextPrayer = resolveUpcomingPrayer();
  renderedUpcomingKey = nextPrayer.key;
  renderedUpcomingUnix = nextPrayer.prayerUnix;
  if (nextNameEl) {
    nextNameEl.textContent = nextPrayer.label;
  }
  if (nextTimeEl) {
    nextTimeEl.textContent = `${nextPrayer.localTime} ${activeSchedule.region_zone}`;
  }

  if (listEl) {
    for (const key of PRAYER_ORDER) {
      const item = listEl.querySelector<HTMLElement>(`[data-prayer="${key}"]`);
      if (!item) continue;
      const clock = item.querySelector<HTMLElement>(".notch-prayer-clock");
      if (clock) {
        clock.textContent = activeSchedule.prayers[key].local_time;
      }
      item.dataset.active = String(key === nextPrayer.key);
    }
  }

  updateCountdownDisplay();
}

function resolveUpcomingPrayer(): {
  key: PrayerName;
  label: string;
  localTime: string;
  prayerUnix: number;
  prevUnix: number;
} {
  const nowSec = Math.floor(Date.now() / 1000);

  if (
    schedulerSnapshot.next_target &&
    schedulerSnapshot.next_target.prayer_time_unix > nowSec
  ) {
    const t = schedulerSnapshot.next_target;
    const prevUnix = computePreviousPrayerUnix(t.prayer, t.prayer_time_unix);
    return {
      key: t.prayer,
      label: t.prayer_label,
      localTime: t.prayer_time_local,
      prayerUnix: t.prayer_time_unix,
      prevUnix,
    };
  }

  if (activeSchedule) {
    for (let i = 0; i < PRAYER_ORDER.length; i += 1) {
      const key = PRAYER_ORDER[i];
      const entry = activeSchedule.prayers[key];
      if (entry.unix_timestamp > nowSec) {
        const prevUnix =
          i > 0
            ? activeSchedule.prayers[PRAYER_ORDER[i - 1]].unix_timestamp
            : entry.unix_timestamp - 6 * 3600;
        return {
          key,
          label: entry.name,
          localTime: entry.local_time,
          prayerUnix: entry.unix_timestamp,
          prevUnix,
        };
      }
    }
    const subuh = activeSchedule.prayers.subuh;
    return {
      key: "subuh",
      label: subuh.name,
      localTime: subuh.local_time,
      prayerUnix: subuh.unix_timestamp + 86400,
      prevUnix: activeSchedule.prayers.isya.unix_timestamp,
    };
  }

  return {
    key: "subuh",
    label: "Subuh",
    localTime: "--:--",
    prayerUnix: nowSec,
    prevUnix: nowSec - 3600,
  };
}

function computePreviousPrayerUnix(
  prayer: PrayerName,
  targetPrayerUnix: number,
): number {
  if (!activeSchedule) {
    return targetPrayerUnix - 4 * 3600;
  }
  const idx = PRAYER_ORDER.indexOf(prayer);
  if (idx > 0) {
    const prev = activeSchedule.prayers[PRAYER_ORDER[idx - 1]].unix_timestamp;
    if (prev < targetPrayerUnix) {
      return prev;
    }
  } else if (activeSchedule.prayers.isya.unix_timestamp < targetPrayerUnix) {
    return activeSchedule.prayers.isya.unix_timestamp;
  }
  return targetPrayerUnix - 6 * 3600;
}

function updateCountdownDisplay(): void {
  const countdownEl = document.querySelector<HTMLElement>("#next-countdown");
  const fillEl = document.querySelector<HTMLElement>("#next-progress-fill");
  if (!countdownEl || !fillEl || !activeSchedule) {
    return;
  }

  const nowSec = Math.floor(Date.now() / 1000);
  const upcoming = resolveUpcomingPrayer();
  if (
    upcoming.key !== renderedUpcomingKey ||
    upcoming.prayerUnix !== renderedUpcomingUnix
  ) {
    renderExpandedSchedule();
    return;
  }
  const remaining = Math.max(0, upcoming.prayerUnix - nowSec);
  countdownEl.textContent = formatCountdown(remaining);

  const span = Math.max(1, upcoming.prayerUnix - upcoming.prevUnix);
  const elapsed = Math.min(span, Math.max(0, nowSec - upcoming.prevUnix));
  const pct = Math.round((elapsed / span) * 100);
  fillEl.style.width = `${pct}%`;
}

/** Starts per-second countdown ONLY while Expanded View is open. */
function startCountdownTimer(): void {
  if (countdownTimerId !== null) {
    return;
  }
  updateCountdownDisplay();
  countdownTimerId = window.setInterval(() => {
    updateCountdownDisplay();
  }, 1000);
}

/** Stops countdown immediately upon collapsing or switching to alert. */
function stopCountdownTimer(): void {
  if (countdownTimerId !== null) {
    window.clearInterval(countdownTimerId);
    countdownTimerId = null;
  }
}

function renderAlertView(): void {
  const kickerEl = document.querySelector<HTMLElement>("#alert-kicker");
  const nameEl = document.querySelector<HTMLElement>("#alert-prayer-name");
  const timeEl = document.querySelector<HTMLElement>("#alert-prayer-time");
  const msgEl = document.querySelector<HTMLElement>("#alert-message");

  if (!kickerEl || !nameEl || !timeEl || !msgEl) {
    return;
  }

  const zone = activeSchedule?.region_zone ?? "";
  if (activeAlert) {
    const { target } = activeAlert;
    const isPre = target.kind === "pre_azan";
    kickerEl.textContent = isPre ? "Pengingat Pra-Azan" : "Waktu Azan";
    nameEl.textContent = target.prayer_label;
    timeEl.textContent = zone
      ? `${target.prayer_time_local} ${zone}`
      : target.prayer_time_local;
    msgEl.textContent = isPre
      ? `${target.pre_azan_minutes} menit lagi menuju waktu salat ${target.prayer_label}.`
      : `Telah masuk waktu salat ${target.prayer_label}.`;
  } else {
    const upcoming = resolveUpcomingPrayer();
    kickerEl.textContent = "Waktu Azan";
    nameEl.textContent = upcoming.label;
    timeEl.textContent = zone
      ? `${upcoming.localTime} ${zone}`
      : upcoming.localTime;
    msgEl.textContent = `Telah masuk waktu salat ${upcoming.label}.`;
  }
}

function renderNotchState(snapshot: NotchStateSnapshot): void {
  const root = document.querySelector<HTMLElement>("#notch-root");
  const pill = document.querySelector<HTMLButtonElement>("#notch-pill");
  const panel = document.querySelector<HTMLElement>("#notch-panel");
  const expandedView = document.querySelector<HTMLElement>("#view-expanded");
  const alertView = document.querySelector<HTMLElement>("#view-alert");
  const settingsView = document.querySelector<HTMLElement>("#view-settings");

  if (!root || !pill || !panel || !expandedView || !alertView || !settingsView) {
    return;
  }

  currentMode = snapshot.mode;
  if (snapshot.mode !== "expanded") {
    isSettingsOpen = false;
  }

  root.dataset.mode = snapshot.mode;
  root.dataset.hover = String(snapshot.hovering_notch_zone);
  root.dataset.approaching = String(isApproachingPrayer);

  const isCollapsed = snapshot.mode === "collapsed";
  const isAlert = snapshot.mode === "alert";
  const showSettings = snapshot.mode === "expanded" && isSettingsOpen;

  pill.setAttribute("aria-expanded", String(!isCollapsed));
  pill.setAttribute("aria-hidden", String(!isCollapsed));
  pill.tabIndex = isCollapsed ? 0 : -1;

  panel.setAttribute("aria-hidden", String(isCollapsed));
  panel.inert = isCollapsed;

  expandedView.hidden = isAlert || showSettings;
  alertView.hidden = !isAlert;
  settingsView.hidden = !showSettings;

  if (snapshot.mode === "expanded" && !showSettings) {
    renderExpandedSchedule();
    startCountdownTimer();
    const nowSec = Math.floor(Date.now() / 1000);
    if (
      !schedulerSnapshot.next_target ||
      schedulerSnapshot.next_target.prayer_time_unix <= nowSec
    ) {
      void refreshSchedulerSnapshot();
    }
  } else {
    stopCountdownTimer();
    if (isAlert) {
      renderAlertView();
    }
  }
}

function openSettingsView(): void {
  const cityInput = document.querySelector<HTMLInputElement>("#input-city");
  const latInput = document.querySelector<HTMLInputElement>("#input-lat");
  const lonInput = document.querySelector<HTMLInputElement>("#input-lon");
  const preAzanInput = document.querySelector<HTMLInputElement>("#input-pre-azan");
  const errEl = document.querySelector<HTMLElement>("#settings-error");

  if (appConfig && cityInput && latInput && lonInput && preAzanInput) {
    cityInput.value = appConfig.city_name;
    latInput.value = String(appConfig.latitude);
    lonInput.value = String(appConfig.longitude);
    preAzanInput.value = String(appConfig.pre_azan_reminder_minutes);
  }
  if (errEl) {
    errEl.hidden = true;
    errEl.textContent = "";
  }

  isSettingsOpen = true;
  void getNotchState().then((snapshot) => {
    renderNotchState({ ...snapshot, mode: "expanded" });
  });
}

async function submitSettingsForm(event: SubmitEvent): Promise<void> {
  event.preventDefault();
  const cityInput = document.querySelector<HTMLInputElement>("#input-city");
  const latInput = document.querySelector<HTMLInputElement>("#input-lat");
  const lonInput = document.querySelector<HTMLInputElement>("#input-lon");
  const preAzanInput = document.querySelector<HTMLInputElement>("#input-pre-azan");
  const errEl = document.querySelector<HTMLElement>("#settings-error");

  if (!cityInput || !latInput || !lonInput || !preAzanInput || !appConfig) {
    return;
  }

  const nextConfig: AppConfig = {
    ...appConfig,
    city_name: cityInput.value.trim(),
    latitude: Number(latInput.value),
    longitude: Number(lonInput.value),
    pre_azan_reminder_minutes: Math.round(Number(preAzanInput.value)),
  };

  try {
    const saved = await saveAppConfig(nextConfig);
    appConfig = saved;

    activeSchedule = await updatePrayerScheduleFromGps({
      gps: {
        latitude: saved.latitude,
        longitude: saved.longitude,
        source: "gps",
        region_label: saved.city_name,
      },
      method: saved.calculation_method,
      adjustments: saved.prayer_offsets,
    });
    schedulerSnapshot = await getNextPrayerTarget();
    applyApproachingState(computeIsApproaching(schedulerSnapshot));

    isSettingsOpen = false;
    const state = await setNotchMode("collapsed");
    renderNotchState(state);
  } catch (err) {
    if (errEl) {
      errEl.textContent = err instanceof Error ? err.message : String(err);
      errEl.hidden = false;
    }
  }
}

async function refreshSchedulerSnapshot(): Promise<void> {
  try {
    schedulerSnapshot = await getNextPrayerTarget();
    applyApproachingState(computeIsApproaching(schedulerSnapshot));
    if (currentMode === "expanded" && !isSettingsOpen) {
      renderExpandedSchedule();
    }
  } catch {
    // Fallback to activeSchedule in resolveUpcomingPrayer().
  }
}

async function dismissAlertAndCollapse(): Promise<void> {
  stopAzanAudio();
  activeAlert = null;
  const next = await setNotchMode("collapsed");
  renderNotchState(next);
  void refreshSchedulerSnapshot();
}

async function toggleAzanSound(): Promise<void> {
  if (!appConfig) {
    return;
  }
  const nextEnabled = !appConfig.azan_sound_enabled;
  if (!nextEnabled) {
    stopAzanAudio();
  }
  try {
    appConfig = await saveAppConfig({
      ...appConfig,
      azan_sound_enabled: nextEnabled,
    });
    renderSoundButton();
  } catch {
    // Keep previous state on save failure.
  }
}

async function bootstrapSchedule(): Promise<void> {
  setScheduleViewState("loading", "Memuat jadwal salat Kemenag RI...");

  try {
    appConfig = await getAppConfig();
    renderSoundButton();

    let schedule = await getActivePrayerSchedule();
    if (!schedule && appConfig) {
      schedule = await updatePrayerScheduleFromGps({
        gps: {
          latitude: appConfig.latitude,
          longitude: appConfig.longitude,
          source: "gps",
          region_label: appConfig.city_name,
        },
        method: appConfig.calculation_method,
        adjustments: appConfig.prayer_offsets,
      });
    }

    activeSchedule = schedule;
    schedulerSnapshot = await getNextPrayerTarget();
    applyApproachingState(computeIsApproaching(schedulerSnapshot));

    if (activeSchedule) {
      renderExpandedSchedule();
    } else {
      setScheduleViewState("empty", "Jadwal salat belum tersedia.");
    }
  } catch (err) {
    const msg = err instanceof Error ? err.message : String(err);
    setScheduleViewState("error", `Gagal memuat jadwal: ${msg}`);
  }
}

function mountStaticIcons(): void {
  const loc = document.querySelector<HTMLElement>("#icon-location");
  const clock = document.querySelector<HTMLElement>("#icon-clock");
  const bell = document.querySelector<HTMLElement>("#icon-alert-bell");
  const check = document.querySelector<HTMLElement>("#icon-dismiss-check");

  if (loc) loc.innerHTML = renderIcon("location");
  if (clock) clock.innerHTML = renderIcon("clock");
  if (bell) bell.innerHTML = renderIcon("bell");
  if (check) check.innerHTML = renderIcon("check");
}

async function initNotchShell(): Promise<void> {
  mountStaticIcons();

  const pill = document.querySelector<HTMLButtonElement>("#notch-pill");
  const btnCollapse = document.querySelector<HTMLButtonElement>("#btn-collapse");
  const btnSoundToggle =
    document.querySelector<HTMLButtonElement>("#btn-sound-toggle");
  const btnRetry =
    document.querySelector<HTMLButtonElement>("#btn-retry-schedule");
  const btnAlertMute =
    document.querySelector<HTMLButtonElement>("#btn-alert-mute");
  const btnDismissAlert =
    document.querySelector<HTMLButtonElement>("#btn-dismiss-alert");
  const settingsForm =
    document.querySelector<HTMLFormElement>("#view-settings");
  const btnSettingsCancel =
    document.querySelector<HTMLButtonElement>("#btn-settings-cancel");
  const btnDetectGps =
    document.querySelector<HTMLButtonElement>("#btn-detect-gps");

  pill?.addEventListener("click", async () => {
    const next = await setNotchMode("expanded");
    renderNotchState(next);
  });

  btnCollapse?.addEventListener("click", async () => {
    const next = await setNotchMode("collapsed");
    renderNotchState(next);
  });

  btnSoundToggle?.addEventListener("click", () => {
    void toggleAzanSound();
  });

  btnRetry?.addEventListener("click", () => {
    void bootstrapSchedule();
  });

  btnAlertMute?.addEventListener("click", () => {
    stopAzanAudio();
    if (appConfig?.azan_sound_enabled) {
      void toggleAzanSound();
    }
  });

  btnDismissAlert?.addEventListener("click", () => {
    void dismissAlertAndCollapse();
  });

  settingsForm?.addEventListener("submit", (event) => {
    void submitSettingsForm(event);
  });

  btnSettingsCancel?.addEventListener("click", () => {
    isSettingsOpen = false;
    void setNotchMode("collapsed").then(renderNotchState);
  });

  btnDetectGps?.addEventListener("click", async () => {
    const errEl = document.querySelector<HTMLElement>("#settings-error");
    const cityInput = document.querySelector<HTMLInputElement>("#input-city");
    const latInput = document.querySelector<HTMLInputElement>("#input-lat");
    const lonInput = document.querySelector<HTMLInputElement>("#input-lon");

    btnDetectGps.disabled = true;
    btnDetectGps.textContent = "Mendeteksi...";
    if (errEl) {
      errEl.hidden = true;
      errEl.textContent = "";
    }

    try {
      const detected = await detectAndApplyGpsLocation();
      activeSchedule = detected;
      schedulerSnapshot = await getNextPrayerTarget();
      applyApproachingState(computeIsApproaching(schedulerSnapshot));

      if (cityInput) cityInput.value = detected.region_label ?? "";
      if (latInput) latInput.value = String(Number(detected.latitude.toFixed(4)));
      if (lonInput) lonInput.value = String(Number(detected.longitude.toFixed(4)));

      isSettingsOpen = false;
      const state = await setNotchMode("expanded");
      renderNotchState(state);
    } catch (err) {
      if (errEl) {
        errEl.textContent = err instanceof Error ? err.message : String(err);
        errEl.hidden = false;
      }
    } finally {
      btnDetectGps.disabled = false;
      btnDetectGps.textContent = "Deteksi GPS";
    }
  });

  await listen(EVENT_TRAY_OPEN_SETTINGS, () => {
    openSettingsView();
  });

  window.addEventListener("keydown", (event) => {
    if (event.key !== "Escape") {
      return;
    }
    if (currentMode === "alert") {
      void dismissAlertAndCollapse();
    } else if (currentMode === "expanded") {
      isSettingsOpen = false;
      void setNotchMode("collapsed").then(renderNotchState);
    }
  });

  await onInteractionChanged((snapshot) => {
    // If Alert was dismissed by cursor entering and leaving the notch, stop audio cleanly.
    const dismissedAlert =
      currentMode === "alert" && snapshot.mode === "collapsed";
    if (dismissedAlert) {
      stopAzanAudio();
      activeAlert = null;
    }
    renderNotchState(snapshot);
    if (dismissedAlert) {
      void refreshSchedulerSnapshot();
    }
  });

  await onPrayerScheduleUpdated((schedule) => {
    activeSchedule = schedule;
    void refreshSchedulerSnapshot();
    if (currentMode === "expanded") {
      renderExpandedSchedule();
    }
  });

  await onAppConfigUpdated((cfg) => {
    appConfig = cfg;
    renderSoundButton();
    if (!cfg.azan_sound_enabled) {
      stopAzanAudio();
    }
    void refreshSchedulerSnapshot();
  });

  await onSchedulerRecalculated((summary) => {
    schedulerSnapshot = summary.snapshot;
    applyApproachingState(computeIsApproaching(summary.snapshot));
    if (currentMode === "expanded") {
      renderExpandedSchedule();
    }
  });

  await onPrayerReminderTriggered((payload) => {
    activeAlert = payload;
    schedulerSnapshot = payload.next_snapshot;
    applyApproachingState(
      payload.target.kind === "pre_azan" ||
        computeIsApproaching(schedulerSnapshot),
    );

    const soundAllowed =
      payload.azan_sound_enabled && (appConfig?.azan_sound_enabled ?? true);
    if (soundAllowed) {
      playTingNingChime();
    }

    void setNotchMode("alert").then(renderNotchState);
  });

  await bootstrapSchedule();

  const initial = await getNotchState();
  renderNotchState(initial);
}

window.addEventListener("DOMContentLoaded", () => {
  void initNotchShell();
});
