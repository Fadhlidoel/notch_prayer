import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

export type NotchMode = "collapsed" | "expanded" | "alert";

export interface NotchStateSnapshot {
  mode: NotchMode;
  hovering_notch_zone: boolean;
  click_through_active: boolean;
}

export interface WindowDiagnostics {
  x: number;
  y: number;
  width: number;
  height: number;
  scale_factor_x100: number;
  decorated: boolean;
  always_on_top: boolean;
  resizable: boolean;
  has_toolwindow_style: boolean;
  has_noactivate_style: boolean;
  has_appwindow_style: boolean;
  has_transparent_style: boolean;
}

export const EVENT_INTERACTION_CHANGED = "notch:interaction-changed";

export function getNotchState(): Promise<NotchStateSnapshot> {
  return invoke<NotchStateSnapshot>("get_notch_state");
}

export function setNotchMode(mode: NotchMode): Promise<NotchStateSnapshot> {
  return invoke<NotchStateSnapshot>("set_notch_mode", { mode });
}

export function setClickThrough(ignore: boolean): Promise<NotchStateSnapshot> {
  return invoke<NotchStateSnapshot>("set_click_through", { ignore });
}

export function getWindowDiagnostics(): Promise<WindowDiagnostics> {
  return invoke<WindowDiagnostics>("get_window_diagnostics");
}

export function repositionNotchTopCenter(): Promise<[number, number]> {
  return invoke<[number, number]>("reposition_notch_top_center");
}

export function onInteractionChanged(
  handler: (snapshot: NotchStateSnapshot) => void,
): Promise<UnlistenFn> {
  return listen<NotchStateSnapshot>(EVENT_INTERACTION_CHANGED, (event) => {
    handler(event.payload);
  });
}
