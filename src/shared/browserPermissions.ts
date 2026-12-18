export const MAX_BROWSER_URL_LENGTH = 2_048;

export function browserOrigin(value: string | URL): string | null {
  try {
    const url = value instanceof URL ? value : new URL(value);
    if (url.toString().length > MAX_BROWSER_URL_LENGTH || !url.hostname) return null;
    if (url.username || url.password) return null;
    return url.protocol === "https:" || url.protocol === "http:" ? url.origin : null;
  } catch {
    return null;
  }
}

// Electron reports both camera and microphone as "media". Never persist a blanket media grant.
export const BROWSER_SITE_PERMISSIONS = [
  "pointerLock", "keyboardLock", "fullscreen",
  "camera", "microphone", "speaker-selection",
  "clipboard-read", "clipboard-sanitized-write", "notifications", "geolocation",
  "idle-detection", "window-management", "mediaKeySystem", "midi", "midiSysex"
] as const;

export type BrowserSitePermission = typeof BROWSER_SITE_PERMISSIONS[number];
export type BrowserSitePermissions = Record<string, BrowserSitePermission[]>;

export function normalizeBrowserSitePermissions(value: unknown): BrowserSitePermissions {
  const result: BrowserSitePermissions = {};
  if (!value || typeof value !== "object" || Array.isArray(value)) return result;
  for (const [origin, grants] of Object.entries(value)) {
    if (browserOrigin(origin) !== origin || !Array.isArray(grants)) continue;
    const allowed = BROWSER_SITE_PERMISSIONS.filter((permission) => grants.includes(permission));
    if (allowed.length) result[origin] = allowed;
  }
  return result;
}
