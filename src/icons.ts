export type NotchIconName = "clock" | "location" | "bell" | "bellOff" | "check";

const ICON_PATHS: Record<NotchIconName, string> = {
  clock:
    '<circle cx="8" cy="8" r="6"/><path d="M8 4.75V8l2.25 1.5"/>',
  location:
    '<path d="M8 14s4.25-3.6 4.25-7a4.25 4.25 0 1 0-8.5 0c0 3.4 4.25 7 4.25 7Z"/><circle cx="8" cy="7" r="1.5"/>',
  bell:
    '<path d="M12.25 10.5H3.75c.75-.75 1.25-1.9 1.25-3.5a3 3 0 1 1 6 0c0 1.6.5 2.75 1.25 3.5Z"/><path d="M6.75 12.5a1.25 1.25 0 0 0 2.5 0"/>',
  bellOff:
    '<path d="M5.1 5.6A3 3 0 0 1 11 7c0 1.3.35 2.3.85 3"/><path d="M3.75 10.5h6.5"/><path d="M6.75 12.5a1.25 1.25 0 0 0 2.5 0"/><path d="m2.5 2.5 11 11"/>',
  check:
    '<path d="m3.5 8.25 3 3 6-6.5"/>',
};

/**
 * Returns a minimal 16x16 inline SVG icon for the monochrome notch UI.
 * Always marked aria-hidden="true"; parent controls must provide an accessible label.
 */
export function renderIcon(name: NotchIconName, className = "np-icon"): string {
  return `<svg class="${className}" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${ICON_PATHS[name]}</svg>`;
}
