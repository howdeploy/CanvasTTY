import type { TranslationKey } from "../../lib/i18n";

export type SettingsSection =
  | "general"
  | "appearance"
  | "controls"
  | "keyboardShortcuts"
  | "agents"
  | "browser"
  | "devices"
  | "plugins"
  | "mascots"
  | "about";

/** Optional destination used by HOME links and search to reveal a specific settings group. */
export interface SettingsDestination {
  section: SettingsSection;
  subtab?: string;
  label?: TranslationKey;
  rawLabel?: string;
}
