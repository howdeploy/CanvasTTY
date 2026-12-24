import { normalizeAgentAccountProfiles } from "../../shared/agentAccountProfiles.ts";
import { normalizeHomeTime } from "../../shared/homeTime.ts";
import { normalizeBrowserSitePermissions, type BrowserSitePermission } from "../../shared/browserPermissions.ts";
import { filterUnavailableProviders } from "../../shared/providerSelections.ts";
import { normalizeContainerTargets } from "../../shared/containerTargets.ts";
import { normalizeProjectHistory } from "./projectHistory.ts";
import { normalizeDuoCursorDesign, normalizeDuoCursorNickname } from "../../shared/canvasDuo.ts";
import { homedir } from "node:os";
import assert from "node:assert/strict";
import { randomUUID } from "node:crypto";
import { dirname, join } from "node:path";
import { mkdir, readFile, rename, rm, writeFile } from "node:fs/promises";
import { isWallpaperId } from "../../shared/wallpaper.ts";
import { isHomeMediaPath } from "./homeMedia.ts";
import { normalizeBackgroundOverrides, normalizeBackgroundPresets } from "../../shared/terminalBackgroundAppearance.ts";
import { normalizeWindowTransparency } from "../../shared/windowTransparency.ts";
import { isTerminalBackgroundId } from "../../shared/terminalBackground.ts";
import { DEFAULT_HERMES_PROFILE, isValidHermesProfileName } from "./hermesProfiles.ts";
import type {
  AgentProviderId,
  AgentCliAvailability,
  ApiProfile,
  ApiProfileProtocol,
  AppSettings,
  AppSkinId,
  BrowserCanvasState,
  CanvasLauncherItemId,
  CanvasRegion,
  CanvasColorId,
  CanvasBackgroundId,
  CanvasOverlayPlacement,
  CanvasWheelCaptureMode,
  CanvasPatternId,
  EdgePanSpeed,
  FileCard,
  FileRootReference,
  FocusActivation,
  HomeAccentColors,
  HomeAccentPresetId,
  HomeGridSize,
  HomeWidgetPlacement,
  LimitProviderId,
  LocaleId,
  MediaFit,
  MinimapInteractionMode,
  PaletteId,
  PluginCanvasInstance,
  PixelSkinPreferredDetail,
  ProviderSecretId,
  RadialLauncherItemId,
  SessionRestoreMode,
  SessionRowColorMode,
  ShortcutBindings,
  TerminalEngineId,
  TerminalLinkOpenMode,
  StickyNote,
  TerminalBorderSkinId,
  ZoomSensitivity
} from "../../shared/contracts";
import {
  API_PROFILE_PROTOCOLS,
  BUNDLED_CANVAS_BACKGROUND_IDS,
  CANVAS_LAUNCHER_ITEMS,
  DEFAULT_BROWSER_OVERLAP_SNAPSHOT_FPS,
  DEFAULT_CANVAS_LAUNCHER_ITEMS,
  DEFAULT_HOME_ACCENT_COLORS,
  DEFAULT_HOME_GRID_SIZE,
  DEFAULT_HOME_LAYOUT,
  DEFAULT_RADIAL_LAUNCHER_ITEMS,
  DEFAULT_SHORTCUTS,
  isBrowserOverlapSnapshotFps,
  keyboardPresetShortcuts,
  shortcutsShareContext,
  CANVAS_REGION_MAX_SIZE,
  CANVAS_REGION_MIN_SIZE,
  DEFAULT_UI_SCALE,
  FILE_CARD_MAX_SIZE,
  HOME_GRID_MAX_COLUMNS,
  HOME_GRID_MAX_ROWS,
  PROVIDER_SECRET_IDS,
  HOME_GRID_MIN_COLUMNS,
  HOME_GRID_MIN_ROWS,
  RADIAL_LAUNCHER_ITEMS,
  STICKY_NOTE_MAX_SIZE,
  STICKY_NOTE_MIN_SIZE,
  UI_SCALE_MAX,
  UI_SCALE_MIN,
  UI_SCALE_STEP
} from "../../shared/contracts.ts";
import { isTerminalBorderSkinId } from "./SkinRegistry.ts";
import { isDefaultLaunchProfile, type DefaultLaunchProfile } from "../../shared/autoMode.ts";
import {
  canvasNavigationPlatform,
  defaultCanvasWheelBinding,
  normalizeCanvasOverrideBinding,
  type CanvasNavigationPlatform
} from "../../shared/canvasNavigation.ts";
import { AGENT_PROVIDERS, LIMIT_PROVIDERS } from "../../shared/contracts.ts";

const LOCALES = new Set<LocaleId>(["ru", "en"]);
const SESSION_RESTORE_MODES = new Set<SessionRestoreMode>(["off", "reopen", "continue"]);
const PALETTES = new Set<PaletteId>(["sage", "lilac", "night"]);
const HOME_ACCENT_PRESETS = new Set<HomeAccentPresetId>(["classic", "warm", "cool", "mono", "custom"]);
const SESSION_ROW_COLOR_MODES = new Set<SessionRowColorMode>(["monochrome", "status"]);
const CANVAS_COLORS = new Set<CanvasColorId>(["sage", "lilac", "night", "sand", "mist", "rose", "slate"]);
const PATTERNS = new Set<CanvasPatternId>(["dots", "grid", "waves", "diagonal", "rings", "none"]);
const APP_SKINS = new Set<AppSkinId>(["classic", "atelier", "signal", "greenhouse", "midnight"]);
const MEDIA_FITS = new Set<MediaFit>(["cover", "contain"]);
// 22: move the legacy F8 background toggle and add the temporary classic-design toggle.
const SETTINGS_VERSION = 22;
const APPEARANCE_SHORTCUT_SETTINGS_VERSION = 22;
const GROK_LAUNCHER_SETTINGS_VERSION = 3;
const EXPANDED_LIMIT_SETTINGS_VERSION = 5;
const QWEN_SETTINGS_VERSION = 6;
const PROVIDER_ADDITIONS_SETTINGS_VERSION = 19;
// Providers appended to the persisted HOME dock for operators whose profile predates them.
const ADDED_AGENT_PROVIDERS: AgentProviderId[] = ["omp", "pi", "cursor", "minimax", "devin", "antigravity"];
const LEGACY_AGENT_PROVIDERS: AgentProviderId[] = ["codex", "claude", "kimi", "opencode", "hermes"];
const PRE_QWEN_AGENT_PROVIDERS: AgentProviderId[] = [...LEGACY_AGENT_PROVIDERS, "grok"];
const AGENT_PROVIDER_SET = new Set<AgentProviderId>(AGENT_PROVIDERS);
const LEGACY_LIMIT_PROVIDERS: LimitProviderId[] = ["codex", "claude", "kimi"];
const PRE_QWEN_LIMIT_PROVIDERS: LimitProviderId[] = [...LEGACY_LIMIT_PROVIDERS, "opencode", "grok"];
const LIMIT_PROVIDER_SET = new Set<LimitProviderId>(LIMIT_PROVIDERS);
const CANVAS_LAUNCHER_ITEM_SET = new Set<CanvasLauncherItemId>(CANVAS_LAUNCHER_ITEMS);
const RADIAL_LAUNCHER_ITEM_SET = new Set<RadialLauncherItemId>(RADIAL_LAUNCHER_ITEMS);
const EDGE_PAN_SPEEDS = new Set<EdgePanSpeed>(["slow", "normal", "fast"]);
const ZOOM_SENSITIVITIES = new Set<ZoomSensitivity>(["slow", "normal", "fast"]);
const FOCUS_ACTIVATIONS = new Set<FocusActivation>(["off", "single", "double"]);
const TERMINAL_LINK_OPEN_MODES = new Set<TerminalLinkOpenMode>(["canvas", "external", "ask"]);
const TERMINAL_ENGINES = new Set<TerminalEngineId>(["ghostty", "xterm"]);
const CANVAS_WHEEL_CAPTURE_MODES = new Set<CanvasWheelCaptureMode>(["off", "always", "key"]);
const CANVAS_OVERLAY_PLACEMENTS = new Set<CanvasOverlayPlacement>([
  "top-left",
  "top-right",
  "bottom-left",
  "bottom-right"
]);
const MINIMAP_INTERACTION_MODES = new Set<MinimapInteractionMode>(["click", "drag"]);
const SHORTCUT_MODIFIERS = new Set(["Ctrl", "Alt", "Shift", "Meta"]);

type CommitSettings = (publish: () => Promise<void>) => Promise<void>;

function availableProviderIds(availability?: AgentCliAvailability): ReadonlySet<AgentProviderId> {
  return new Set(availability ? AGENT_PROVIDERS.filter((provider) => availability[provider]) : AGENT_PROVIDERS);
}

export class SettingsStore {
  private readonly filePath: string;
  private readonly platform: CanvasNavigationPlatform;
  private readonly projectPlatform: string;
  private readonly defaults: AppSettings;
  private value: AppSettings;
  private hasPersistedLegacyWheelCapture = false;
  private writeQueue = Promise.resolve();
  private persistenceError: Error | null = null;
  private newProfile = false;
  private availableProviders: ReadonlySet<AgentProviderId>;

  constructor(userDataPath: string, systemLocale: string, platform: string = process.platform, availability?: AgentCliAvailability) {
    this.filePath = join(userDataPath, "settings.json");
    this.platform = canvasNavigationPlatform(platform);
    this.projectPlatform = platform;
    this.defaults = createDefaults(systemLocale, platform);
    this.availableProviders = availableProviderIds(availability);
    this.value = filterUnavailableProviders(this.defaults, this.availableProviders);
  }

  async load(resolveAvailability?: (overrides: AppSettings["providerCliOverrides"]) => AgentCliAvailability): Promise<AppSettings> {
    let sourceRead = false;
    let resolvingAvailability = false;
    try {
      const raw = await readFile(this.filePath, "utf8");
      const candidate: unknown = JSON.parse(raw);
      if ((!candidate || typeof candidate !== "object" || Array.isArray(candidate))) {
        throw new SyntaxError("CanvasTTY settings root must be an object.");
      }
      sourceRead = true;
      const source = candidate && typeof candidate === "object" ? candidate as Record<string, unknown> : {};
      const persistedLauncherProviders = Array.isArray(source.homeLauncherProviders)
        ? source.homeLauncherProviders
        : null;
      const persistedLimitProviders = Array.isArray(source.homeLimitProviders)
        ? source.homeLimitProviders
        : null;
      const persistedVersion = typeof source.settingsVersion === "number" ? source.settingsVersion : 0;
      const futureVersion = persistedVersion > SETTINGS_VERSION;
      this.persistenceError = futureVersion
        ? new Error(`CanvasTTY settings version ${persistedVersion} is newer than supported version ${SETTINGS_VERSION}; the original settings are preserved.`)
        : null;
      const needsGrokLauncherMigration = persistedVersion < GROK_LAUNCHER_SETTINGS_VERSION
        && persistedLauncherProviders !== null
        && !persistedLauncherProviders.includes("grok");
      const needsExpandedLimitMigration = persistedVersion < EXPANDED_LIMIT_SETTINGS_VERSION
        && isLegacyDefaultLimitSelection(persistedLimitProviders);
      const needsQwenLauncherMigration = persistedVersion < QWEN_SETTINGS_VERSION
        && (
          isPreQwenDefaultSelection(persistedLauncherProviders, PRE_QWEN_AGENT_PROVIDERS)
          || isPreQwenDefaultSelection(persistedLauncherProviders, LEGACY_AGENT_PROVIDERS)
        );
      const needsQwenLimitMigration = persistedVersion < QWEN_SETTINGS_VERSION
        && isPreQwenDefaultSelection(persistedLimitProviders, PRE_QWEN_LIMIT_PROVIDERS);
      const needsProviderAdditionsMigration = persistedVersion < PROVIDER_ADDITIONS_SETTINGS_VERSION
        && persistedLauncherProviders !== null
        && ADDED_AGENT_PROVIDERS.some((provider) => !persistedLauncherProviders.includes(provider));
      this.hasPersistedLegacyWheelCapture = Object.hasOwn(source, "zoomOverApplications");
      const needsMigration = !("useScrollWheelToZoom" in source)
        || !("keyboardPreset" in source)
        || (source.keyboardPreset === "linux"
          && (source.shortcuts as Partial<ShortcutBindings> | undefined)?.terminalCopy === "Ctrl+C")
        || (source.keyboardPreset === "windows"
          && (source.shortcuts as Partial<ShortcutBindings> | undefined)?.terminalCopy === "Ctrl+Shift+C")
        || !("canvasNavigationOverride" in source)
        || !("canvasWheelOverride" in source)
        || !("canvasWheelCaptureMode" in source)
        || !("homeAccentPreset" in source)
        || !("homeAccentColors" in source)
        || !("sessionRowColorMode" in source)
        || !("homeLauncherProviders" in source)
        || !("homeLimitProviders" in source)
        || !("canvasLauncherItems" in source)
        || !("radialLauncherItems" in source)
        || !("radialLauncherEnabled" in source)
        || !("agentLifecycleHooksEnabled" in source)
        || !("claudeCodeMcpEnabled" in source)
        || !("grokAcpEnabled" in source)
        || !("kimiAcpEnabled" in source)
        || !("baseProtectionEnabled" in source)
        || !("confirmCloseWindow" in source)
        || !("systemWindowPosition" in source)
        || !("terminalPadding" in source)
        || !("terminalPaddingPx" in source)
        || !("uiScale" in source)
        || !("canvasColor" in source)
        || !("canvasBackground" in source)
        || !("minimapPlacement" in source)
        || !("minimapInteractionMode" in source)
        || !("shortcutHintsPlacement" in source)
        || !("canvasControlsPlacement" in source)
        || !("attentionQueueVisible" in source)
        || !("attentionQueuePlacement" in source)
        || !("agentChatHistoryVisible" in source)
        || !("agentChatHistoryPlacement" in source)
        || !("agentChatHistoryExpandMode" in source)
        || !("agentChatHistorySearchAgents" in source)
        || !("agentChatHistorySearchSessions" in source)
        || !("agentControlEnabled" in source)
        || !("defaultLaunchProfiles" in source)
        || !("agentAccountProfiles" in source)
        || !("providerCliOverrides" in source)
        || !("sessionRestoreMode" in source)
        || !("terminalEngine" in source)
        || !("terminalLinkOpenMode" in source)
        || !("persistCanvasRegions" in source)
        || !("persistStickyNotes" in source)
        || !("persistMaterials" in source)
        || !("canvasRegions" in source)
        || !("stickyNotes" in source)
        || !("fileCards" in source)
        || !("apiProfiles" in source)
        || source.canvasColor === "palette"
        || source.settingsVersion !== SETTINGS_VERSION;
      let migratedCandidate: Record<string, unknown> = source;
      if (persistedVersion < APPEARANCE_SHORTCUT_SETTINGS_VERSION) {
        const shortcuts = source.shortcuts && typeof source.shortcuts === "object"
          ? { ...source.shortcuts as Partial<ShortcutBindings> } : {};
        // Missing bindings inherit the new defaults, unless an existing user binding owns them.
        if (typeof shortcuts.momEntered === "string" && shortcuts.momEntered.toLowerCase() === "f8") delete shortcuts.momEntered;
        for (const action of ["momEntered", "disableDesign"] as const) {
          if (shortcuts[action] !== undefined) continue;
          const binding = DEFAULT_SHORTCUTS[action].toLowerCase();
          if ([...Object.values(shortcuts), source.canvasWheelOverride, source.canvasNavigationOverride]
            .some((value) => typeof value === "string" && value.toLowerCase() === binding)) shortcuts[action] = "";
        }
        migratedCandidate = { ...migratedCandidate, shortcuts };
      }
      if (needsGrokLauncherMigration && persistedLauncherProviders) {
        migratedCandidate = { ...migratedCandidate, homeLauncherProviders: [...persistedLauncherProviders, "grok"] };
      }
      if (needsExpandedLimitMigration) {
        migratedCandidate = { ...migratedCandidate, homeLimitProviders: [...LIMIT_PROVIDERS] };
      }
      if (needsQwenLauncherMigration && persistedLauncherProviders) {
        migratedCandidate = { ...migratedCandidate, homeLauncherProviders: [...AGENT_PROVIDERS] };
      }
      if (needsQwenLimitMigration) {
        migratedCandidate = { ...migratedCandidate, homeLimitProviders: [...LIMIT_PROVIDERS] };
      }
      if (needsProviderAdditionsMigration) {
        // Append to whatever the earlier launcher migrations produced, so a pre-Grok or
        // pre-Qwen profile keeps their additions too. Only the providers this build adds
        // are appended: a curated dock keeps its order, and the agents the operator
        // deliberately turned off stay off.
        const current = Array.isArray(migratedCandidate.homeLauncherProviders)
          ? migratedCandidate.homeLauncherProviders as string[]
          : null;
        const added = current
          ? ADDED_AGENT_PROVIDERS.filter((provider) => !current.includes(provider))
          : [];
        if (current && added.length > 0) {
          migratedCandidate = {
            ...migratedCandidate,
            homeLauncherProviders: [...current, ...added]
          };
        }
      }
      const normalized = normalizeSettings(migratedCandidate, {
        ...this.defaults,
        useScrollWheelToZoom: true,
        onboardingCompleted: true,
        homeClockDesign: "classic"
      }, this.platform, this.projectPlatform);
      // Resolve custom CLI paths before pruning and persisting the user's selections.
      if (resolveAvailability) {
        resolvingAvailability = true;
        const availability = resolveAvailability(normalized.providerCliOverrides);
        assert(AGENT_PROVIDERS.every((id) => typeof availability[id] === "boolean"), "Incomplete CLI availability during settings load");
        this.availableProviders = availableProviderIds(availability);
        resolvingAvailability = false;
      }
      this.value = filterUnavailableProviders(normalized, this.availableProviders);
      const availabilityChanged = normalized !== this.value;
      if (!this.value.persistCanvasRegions) this.value.canvasRegions = [];
      if (!this.value.persistStickyNotes) this.value.stickyNotes = [];
      if (!futureVersion && (needsMigration || availabilityChanged)) await this.queuePersist();
    } catch (error) {
      if (resolvingAvailability) throw error;
      if (isMissingFile(error)) {
        this.persistenceError = null;
        await this.queuePersist();
        this.newProfile = true;
      } else if (!sourceRead) {
        // Defaults may be used in memory, but never replace a source we could not read.
        // A malformed file can be replaced only after its exact contents are kept aside.
        this.persistenceError = new Error("CanvasTTY settings could not be loaded; the original settings are preserved.", { cause: error });
        if (error instanceof SyntaxError) {
          try {
            await rename(this.filePath, `${this.filePath}.corrupt-${randomUUID()}`);
            this.persistenceError = null;
          } catch (backupError) {
            this.persistenceError = new Error("CanvasTTY corrupt settings could not be preserved; writing is disabled.", { cause: backupError });
          }
          if (!this.persistenceError) await this.queuePersist();
        }
        console.warn("CanvasTTY settings could not be loaded; defaults are used.", error);
      } else {
        console.warn("CanvasTTY settings could not be loaded; defaults are used.", error);
      }
    }

    return this.get();
  }

  get(): AppSettings {
    return structuredClone(this.value);
  }

  browserPermissionsFor(origin: string): readonly BrowserSitePermission[] {
    return this.value.browserSitePermissions[origin] ?? [];
  }

  getWithAvailability(): { availability: AgentCliAvailability; settings: AppSettings } {
    return {
      availability: Object.fromEntries(
        AGENT_PROVIDERS.map((provider) => [provider, this.availableProviders.has(provider)])
      ) as AgentCliAvailability,
      settings: this.get()
    };
  }

  get isNewProfile(): boolean {
    return this.newProfile;
  }

  async setAvailableProviders(availability: AgentCliAvailability): Promise<AppSettings> {
    return (await this.applyAvailableProviders(() => availability, false)).settings;
  }

  async refreshAvailableProviders(
    resolveAvailability: (overrides: AppSettings["providerCliOverrides"]) => AgentCliAvailability
  ): Promise<{ availability: AgentCliAvailability; settings: AppSettings }> {
    return this.applyAvailableProviders(resolveAvailability, true);
  }

  private async applyAvailableProviders(
    resolveAvailability: (overrides: AppSettings["providerCliOverrides"]) => AgentCliAvailability,
    validate: boolean
  ): Promise<{ availability: AgentCliAvailability; settings: AppSettings }> {
    let availability!: AgentCliAvailability;
    // Filter in queue order: a snapshot taken while an update() is still
    // writing lacks that update, and persisting it afterwards dropped the
    // update from the file (it stayed only in memory).
    const write = this.writeQueue.catch(() => undefined).then(async () => {
      availability = resolveAvailability(this.value.providerCliOverrides);
      if (validate) {
        assert(AGENT_PROVIDERS.every((id) => typeof availability[id] === "boolean"), "Incomplete CLI availability");
      }
      this.availableProviders = availableProviderIds(availability);
      const filtered = filterUnavailableProviders(this.value, this.availableProviders);
      if (this.value !== filtered) {
        await this.persist(filtered);
        this.value = filtered;
      }
    });
    this.writeQueue = write;
    await write;
    return { availability, settings: this.get() };
  }

  async update(patch: Partial<AppSettings>): Promise<AppSettings> {
    const updatePatch = structuredClone(patch);
    return this.enqueueUpdate(() => updatePatch);
  }

  /** Derive from the head of the write queue. A companion transaction can publish the staged file on success. */
  async updateLatest(derive: (latest: AppSettings) => Partial<AppSettings>, commitWith?: CommitSettings): Promise<AppSettings> {
    return this.enqueueUpdate(() => derive(this.get()), commitWith);
  }

  private async enqueueUpdate(derive: () => Partial<AppSettings>, commitWith?: CommitSettings): Promise<AppSettings> {
    const write = this.writeQueue.catch(() => undefined).then(async () => {
      const updatePatch = derive();
      const nextHasPersistedLegacyWheelCapture = this.hasPersistedLegacyWheelCapture
        || updatePatch.canvasWheelCaptureMode !== undefined;
      const nextPatch = updatePatch.canvasWheelCaptureMode === "key"
        && updatePatch.canvasWheelOverride === undefined
        && this.value.canvasWheelOverride === null
        ? { ...updatePatch, canvasWheelOverride: defaultCanvasWheelBinding(this.platform) }
        : updatePatch;
      const nextValue = filterUnavailableProviders(
        activateAccountProfileSelections(this.value, normalizeSettings({ ...this.value, ...nextPatch }, this.value, this.platform, this.projectPlatform), nextPatch),
        this.availableProviders
      );

      await this.persist(nextValue, nextHasPersistedLegacyWheelCapture, commitWith);
      this.value = nextValue;
      this.hasPersistedLegacyWheelCapture = nextHasPersistedLegacyWheelCapture;
    });
    this.writeQueue = write;
    await write;
    return this.get();
  }

  private queuePersist(
    value: AppSettings = this.value,
    hasPersistedLegacyWheelCapture = this.hasPersistedLegacyWheelCapture
  ): Promise<void> {
    const write = this.writeQueue.catch(() => undefined)
      .then(() => this.persist(value, hasPersistedLegacyWheelCapture));
    this.writeQueue = write;
    return write;
  }

  private persist(
    value: AppSettings = this.value,
    hasPersistedLegacyWheelCapture = this.hasPersistedLegacyWheelCapture,
    commitWith?: CommitSettings
  ): Promise<void> {
    if (this.persistenceError) return Promise.reject(this.persistenceError);
    const persistedValue: Partial<AppSettings> & {
      settingsVersion: number;
      zoomOverApplications?: boolean;
    } = {
      ...value,
      canvasRegions: value.persistCanvasRegions ? value.canvasRegions : [],
      stickyNotes: value.persistStickyNotes ? value.stickyNotes : [],
      settingsVersion: SETTINGS_VERSION
    };
    if (hasPersistedLegacyWheelCapture) {
      persistedValue.zoomOverApplications = value.canvasWheelCaptureMode === "always";
    }
    const snapshot = JSON.stringify(persistedValue, null, 2);
    const temporaryPath = `${this.filePath}.${randomUUID()}.tmp`;

    return (async () => {
      await mkdir(dirname(this.filePath), { recursive: true });
      try {
        await writeFile(temporaryPath, snapshot, { mode: 0o600, flag: "wx" });
        const publish = () => rename(temporaryPath, this.filePath);
        if (commitWith) await commitWith(publish);
        else await publish();
      } catch (error) {
        await rm(temporaryPath, { force: true }).catch(() => undefined);
        throw error;
      }
    })();
  }
}

/** The old boolean migrates as it behaved: saved windows continued their conversations. */
function normalizeSessionRestoreMode(source: Record<string, unknown>, fallback: SessionRestoreMode | undefined): SessionRestoreMode {
  if (SESSION_RESTORE_MODES.has(source.sessionRestoreMode as SessionRestoreMode)) {
    return source.sessionRestoreMode as SessionRestoreMode;
  }
  if (typeof source.restoreTerminalSessions === "boolean") return source.restoreTerminalSessions ? "continue" : "off";
  return fallback ?? "off";
}

function isLegacyDefaultLimitSelection(candidate: unknown[] | null): boolean {
  return candidate !== null
    && candidate.length === LEGACY_LIMIT_PROVIDERS.length
    && LEGACY_LIMIT_PROVIDERS.every((provider) => candidate.includes(provider));
}

function isPreQwenDefaultSelection<T extends string>(candidate: unknown[] | null, providers: readonly T[]): boolean {
  return candidate !== null
    && candidate.length === providers.length
    && providers.every((provider) => candidate.includes(provider));
}

function createDefaults(systemLocale: string, platform: string): AppSettings {
  return {
    locale: systemLocale.toLowerCase().startsWith("ru") ? "ru" : "en",
    sessionRestoreMode: "off",
    persistCanvasRegions: true,
    persistStickyNotes: true,
    persistMaterials: true,
    palette: "sage",
    homeAccentPreset: "classic",
    homeAccentColors: { ...DEFAULT_HOME_ACCENT_COLORS },
    sessionRowColorMode: "status",
    homeLauncherProviders: [...AGENT_PROVIDERS],
    homeLimitProviders: [...LIMIT_PROVIDERS],
    canvasLauncherItems: [...DEFAULT_CANVAS_LAUNCHER_ITEMS],
    radialLauncherItems: [...DEFAULT_RADIAL_LAUNCHER_ITEMS],
    radialLauncherEnabled: false,
    agentLifecycleHooksEnabled: true,
    claudeCodeMcpEnabled: false,
    grokAcpEnabled: false,
    kimiAcpEnabled: false,
    baseProtectionEnabled: false,
    confirmCloseWindow: true,
    expertSettingsEnabled: false,
    onboardingCompleted: false,
    openAniOsEnabled: true,
    systemWindowPosition: "center",
    terminalPadding: "comfortable",
    terminalPaddingPx: 16,
    uiScale: DEFAULT_UI_SCALE,
    uiFont: "",
    monoFont: "",
    canvasColor: "sage",
    windowTransparency: {},
    canvasBackground: "none",
    canvasBackgroundPaused: false,
    canvasBackgroundFit: "cover",
    pattern: "dots",
    terminalBorderSkin: "classic",
    terminalBackground: "none",
    terminalBackgroundBrightness: 45,
    terminalBackgroundContrast: 100,
    terminalBackgroundSaturation: 100,
    terminalBackgroundPaused: false,
    terminalBackgroundSpeed: 1,
    terminalBackgroundScale: 100,
    terminalBackgroundOffsetX: 0,
    terminalBackgroundOffsetY: 0,
    terminalBackgroundReadability: true,
    terminalBackgroundReadabilityStrength: 86,
    terminalBackgroundPauseOnOutput: false,
    terminalBackgroundFocusDimming: false,
    terminalBackgroundSynchronized: false,
    terminalBackgroundPauseInactive: false,
    terminalBackgroundOverrides: {},
    terminalBackgroundPresets: [],
    terminalBackgroundFavorites: [],
    terminalBackgroundDeleted: [],
    terminalSkinDetail: "detailed",
    terminalSkinAnimationEnabled: true,
    appSkin: "classic",
    snapToGrid: true,
    copyOnSelect: false,
    terminalEngine: "ghostty",
    terminalLinkOpenMode: "ask",
    invertTerminalWheel: false,
    invertCanvasWheel: false,
    edgePan: false,
    edgePanSpeed: "normal",
    zoomSensitivity: "normal",
    useScrollWheelToZoom: false,
    canvasWheelCaptureMode: "key",
    canvasWheelOverride: defaultCanvasWheelBinding(canvasNavigationPlatform(platform)),
    canvasNavigationOverride: "Alt",
    focusActivation: "off",
    hoverFocus: false,
    hoverFocusSpeed: "normal",
    showShortcutHints: true,
    minimapPlacement: "top-right",
    minimapInteractionMode: "click",
    shortcutHintsPlacement: "bottom-right",
    canvasControlsPlacement: "bottom-left",
    keyboardPreset: platform === "darwin" ? "macos" : platform === "win32" ? "windows" : "linux",
    shortcuts: keyboardPresetShortcuts(platform === "darwin" ? "macos" : platform === "win32" ? "windows" : "linux"),
    mediaPath: null,
    mediaFit: "cover",
    lastDirectory: homedir(),
    projectHistory: [],
    lastHermesProfile: DEFAULT_HERMES_PROFILE,
    acknowledgedDangerousProfiles: [],
    apiProfiles: [],
    homeGridSize: { ...DEFAULT_HOME_GRID_SIZE },
    homeLayout: structuredClone(DEFAULT_HOME_LAYOUT),
    homeClockDesign: "new",
    homeClockBackgroundBrightness: 100,
    homeClockBackgroundContrast: 100,
    canvasRegions: [],
    stickyNotes: [],
    pluginCanvas: [],
    fileCards: [],
    browserCanvas: null,
    browserSitePermissions: {},
    browserAgentAccess: true,
    browserShowAgentPresence: true,
    browserRestoreTabs: true,
    browserPauseHiddenTabs: true,
    browserOverlapSnapshotFps: DEFAULT_BROWSER_OVERLAP_SNAPSHOT_FPS,
    attentionNotifications: true,
    attentionQueueVisible: true,
    attentionQueuePlacement: "bottom-right",
    agentChatHistoryVisible: false,
    agentChatHistoryPlacement: "top-left",
    agentChatHistoryExpandMode: "click",
    agentChatHistorySearchAgents: "current",
    agentChatHistorySearchSessions: "filtered",
    agentControlEnabled: false,
    agentIsolation: "off",
    orchestrationMaxDepth: DEFAULT_ORCHESTRATION_MAX_DEPTH,
    orchestrationMaxSubagents: DEFAULT_ORCHESTRATION_MAX_SUBAGENTS,
    defaultLaunchProfile: "auto",
    defaultLaunchProfiles: {},
    agentAccountProfiles: [],
    providerCliOverrides: {},
    containerTargets: []
  };
}

export const DEFAULT_ORCHESTRATION_MAX_DEPTH = 2;
export const DEFAULT_ORCHESTRATION_MAX_SUBAGENTS = 8;
export const MAX_ORCHESTRATION_DEPTH = 4;
export const MAX_ORCHESTRATION_SUBAGENTS = 32;

function boundedInteger(value: unknown, minimum: number, maximum: number, fallback: number): number {
  return typeof value === "number" && Number.isInteger(value) && value >= minimum && value <= maximum ? value : fallback;
}

const API_PROFILE_PROTOCOL_SET = new Set<ApiProfileProtocol>(API_PROFILE_PROTOCOLS);
const MAX_API_PROFILES = 32;

// Invalid entries are dropped, never repaired: a profile that no longer matches
// the schema must disappear rather than silently point a runtime at a wrong
// endpoint or credential.
export function normalizeApiProfiles(
  value: unknown,
  fallback: readonly ApiProfile[]
): ApiProfile[] {
  if (!Array.isArray(value)) return [...fallback];
  const seen = new Set<string>();
  const profiles: ApiProfile[] = [];
  for (const candidate of value) {
    if (profiles.length >= MAX_API_PROFILES) break;
    if (!candidate || typeof candidate !== "object" || Array.isArray(candidate)) continue;
    const record = candidate as Record<string, unknown>;
    const id = typeof record.id === "string" && record.id.length > 0 && record.id.length <= 64 ? record.id : null;
    const name = typeof record.name === "string" && record.name.trim().length > 0 && record.name.length <= 80 ? record.name : null;
    const protocol = API_PROFILE_PROTOCOL_SET.has(record.protocol as ApiProfileProtocol)
      ? record.protocol as ApiProfileProtocol
      : null;
    const secretRef = (PROVIDER_SECRET_IDS as readonly string[]).includes(record.secretRef as string)
      ? record.secretRef as ProviderSecretId
      : null;
    const baseUrl = record.baseUrl === undefined
      ? undefined
      : typeof record.baseUrl === "string" && /^https:\/\//u.test(record.baseUrl) && record.baseUrl.length <= 500
        ? record.baseUrl
        : "invalid";
    const defaultModel = typeof record.defaultModel === "string" && record.defaultModel.trim().length > 0 && record.defaultModel.length <= 200
      ? record.defaultModel
      : undefined;
    if (!id || seen.has(id) || !name || !protocol || !secretRef || baseUrl === "invalid") continue;
    seen.add(id);
    profiles.push(baseUrl || defaultModel
      ? { id, name, protocol, ...(baseUrl ? { baseUrl } : {}), secretRef, ...(defaultModel ? { defaultModel } : {}) }
      : { id, name, protocol, secretRef });
  }
  return profiles;
}

export function normalizeSettings(
  candidate: unknown,
  fallback: AppSettings,
  platform: CanvasNavigationPlatform = canvasNavigationPlatform(process.platform),
  projectPlatform: string = process.platform
): AppSettings {
  if (!candidate || typeof candidate !== "object") {
    return fallback;
  }

  const source = candidate as Partial<AppSettings> & { zoomOverApplications?: unknown };
  // Only an absolute path to a supported image is kept; anything else keeps the
  // previous choice. The main process reads this file for the Home screen.
  const mediaPath = source.mediaPath === null || isHomeMediaPath(source.mediaPath)
    ? source.mediaPath
    : isHomeMediaPath(fallback.mediaPath) ? fallback.mediaPath : null;
  const acknowledged = Array.isArray(source.acknowledgedDangerousProfiles)
    ? source.acknowledgedDangerousProfiles.filter(
      (provider): provider is AgentProviderId => AGENT_PROVIDER_SET.has(provider as AgentProviderId)
    )
    : fallback.acknowledgedDangerousProfiles;
  // Correct named platform defaults; Custom keeps its saved binding.
  const shortcuts = normalizeShortcuts(
    source.keyboardPreset === "linux" && source.shortcuts?.terminalCopy === "Ctrl+C"
      ? { ...source.shortcuts, terminalCopy: "Ctrl+Shift+C" }
      : source.keyboardPreset === "windows" && source.shortcuts?.terminalCopy === "Ctrl+Shift+C"
        ? { ...source.shortcuts, terminalCopy: "Ctrl+C" }
        : source.shortcuts,
    fallback.shortcuts
  );
  const navigationOverrideCandidate = source.canvasNavigationOverride === undefined
    ? fallback.canvasNavigationOverride
    : source.canvasNavigationOverride;
  const canvasNavigationOverride = navigationOverrideCandidate === null
    ? null
    : normalizeCanvasOverrideBinding(
      navigationOverrideCandidate,
      Object.values(shortcuts)
    );
  const wheelCapture = normalizeCanvasWheelCapture(source, fallback, platform, Object.values(shortcuts));
  const homeGridSize = normalizeHomeGridSize(
    source.homeGridSize,
    fallback.homeGridSize ?? DEFAULT_HOME_GRID_SIZE
  );
  const homeLayout = normalizeHomeLayout(
    source.homeLayout,
    fallback.homeLayout ?? DEFAULT_HOME_LAYOUT,
    homeGridSize
  );
  const pluginCanvas = normalizePluginCanvas(source.pluginCanvas, fallback.pluginCanvas ?? []);
  const fileCards = normalizeFileCards(source.fileCards, fallback.fileCards ?? []);
  const canvasRegions = normalizeCanvasRegions(source.canvasRegions, fallback.canvasRegions ?? []);
  const stickyNotes = normalizeStickyNotes(source.stickyNotes, fallback.stickyNotes ?? []);
  const browserCanvas = normalizeBrowserCanvas(source.browserCanvas, fallback.browserCanvas ?? null);
  const homeAccentColors = normalizeHomeAccentColors(
    source.homeAccentColors,
    fallback.homeAccentColors ?? DEFAULT_HOME_ACCENT_COLORS
  );
  const homeLauncherProviders = normalizeAgentProviderSelection(
    source.homeLauncherProviders,
    fallback.homeLauncherProviders ?? [...AGENT_PROVIDERS]
  );
  const homeLimitProviders = normalizeLimitProviderSelection(
    source.homeLimitProviders,
    fallback.homeLimitProviders ?? LIMIT_PROVIDERS
  );
  const canvasLauncherItems = normalizeCanvasLauncherItems(
    source.canvasLauncherItems,
    fallback.canvasLauncherItems ?? DEFAULT_CANVAS_LAUNCHER_ITEMS
  );
  const radialLauncherItems = normalizeRadialLauncherItems(
    source.radialLauncherItems,
    fallback.radialLauncherItems ?? DEFAULT_RADIAL_LAUNCHER_ITEMS
  );
  const defaultLaunchProfiles = normalizeDefaultLaunchProfiles(
    source.defaultLaunchProfiles,
    fallback.defaultLaunchProfiles ?? {}
  );
  const providerCliOverrides = normalizeProviderCliOverrides(
    source.providerCliOverrides,
    fallback.providerCliOverrides ?? {}
  );
  const palette = PALETTES.has(source.palette as PaletteId) ? source.palette as PaletteId : fallback.palette;
  const canvasColorCandidate = (source as Record<string, unknown>).canvasColor;
  const canvasColor = canvasColorCandidate === undefined || canvasColorCandidate === "palette"
    ? palette
    : CANVAS_COLORS.has(canvasColorCandidate as CanvasColorId)
      ? canvasColorCandidate as CanvasColorId
      : fallback.canvasColor;
  // Preserve the visible background once when loading a profile from before independent backgrounds.
  const canvasBackgroundCandidate = source.canvasBackground === undefined
    ? source.terminalBorderSkin
    : source.canvasBackground;
  const canvasBackground: CanvasBackgroundId = isWallpaperId(canvasBackgroundCandidate) || canvasBackgroundCandidate === "none"
    || (BUNDLED_CANVAS_BACKGROUND_IDS as readonly unknown[]).includes(canvasBackgroundCandidate)
    || (typeof canvasBackgroundCandidate === "string" && canvasBackgroundCandidate.startsWith("pixel:")
      && isTerminalBorderSkinId(canvasBackgroundCandidate))
    ? canvasBackgroundCandidate as CanvasBackgroundId
    : fallback.canvasBackground ?? "none";

  return {
    locale: LOCALES.has(source.locale as LocaleId) ? source.locale as LocaleId : fallback.locale,
    sessionRestoreMode: normalizeSessionRestoreMode(source as Record<string, unknown>, fallback.sessionRestoreMode),
    persistCanvasRegions: typeof source.persistCanvasRegions === "boolean"
      ? source.persistCanvasRegions
      : fallback.persistCanvasRegions ?? true,
    persistStickyNotes: typeof source.persistStickyNotes === "boolean"
      ? source.persistStickyNotes
      : fallback.persistStickyNotes ?? true,
    persistMaterials: typeof source.persistMaterials === "boolean"
      ? source.persistMaterials
      : fallback.persistMaterials ?? true,
    palette,
    homeAccentPreset: HOME_ACCENT_PRESETS.has(source.homeAccentPreset as HomeAccentPresetId)
      ? source.homeAccentPreset as HomeAccentPresetId
      : fallback.homeAccentPreset,
    homeAccentColors,
    sessionRowColorMode: SESSION_ROW_COLOR_MODES.has(source.sessionRowColorMode as SessionRowColorMode)
      ? source.sessionRowColorMode as SessionRowColorMode
      : fallback.sessionRowColorMode ?? "status",
    homeLauncherProviders,
    homeLimitProviders,
    canvasLauncherItems,
    radialLauncherItems,
    radialLauncherEnabled: typeof source.radialLauncherEnabled === "boolean"
      ? source.radialLauncherEnabled
      : fallback.radialLauncherEnabled ?? false,
    agentLifecycleHooksEnabled: typeof source.agentLifecycleHooksEnabled === "boolean"
      ? source.agentLifecycleHooksEnabled
      : fallback.agentLifecycleHooksEnabled,
    claudeCodeMcpEnabled: source.claudeCodeMcpEnabled === true,
    grokAcpEnabled: source.grokAcpEnabled === true,
    kimiAcpEnabled: source.kimiAcpEnabled === true,
    // Preserve explicit choices; new profiles opt in to protection.
    baseProtectionEnabled: typeof source.baseProtectionEnabled === "boolean"
      ? source.baseProtectionEnabled
      : fallback.baseProtectionEnabled ?? false,
    confirmCloseWindow: typeof source.confirmCloseWindow === "boolean"
      ? source.confirmCloseWindow
      : fallback.confirmCloseWindow ?? true,
    expertSettingsEnabled: typeof source.expertSettingsEnabled === "boolean"
      ? source.expertSettingsEnabled
      : fallback.expertSettingsEnabled ?? false,
    onboardingCompleted: typeof source.onboardingCompleted === "boolean"
      ? source.onboardingCompleted
      : fallback.onboardingCompleted ?? true,
    openAniOsEnabled: typeof source.openAniOsEnabled === "boolean"
      ? source.openAniOsEnabled
      : fallback.openAniOsEnabled ?? true,
    systemWindowPosition: source.systemWindowPosition === "left" || source.systemWindowPosition === "right"
      ? source.systemWindowPosition
      : source.systemWindowPosition === "center"
        ? "center"
        : fallback.systemWindowPosition ?? "center",
    terminalPadding: source.terminalPadding === "none" || source.terminalPadding === "spacious" || source.terminalPadding === "comfortable" || source.terminalPadding === "custom"
      ? source.terminalPadding
      : fallback.terminalPadding ?? "comfortable",
    terminalPaddingPx: typeof source.terminalPaddingPx === "number" && Number.isFinite(source.terminalPaddingPx)
      ? Math.max(0, Math.min(48, Math.round(source.terminalPaddingPx)))
      : fallback.terminalPaddingPx ?? 16,
    uiScale: normalizeUiScale(source.uiScale, fallback.uiScale ?? DEFAULT_UI_SCALE),
    uiFont: typeof source.uiFont === "string"
      ? source.uiFont.replace(/["';{}<>]/gu, "").trim().slice(0, 120)
      : fallback.uiFont ?? "",
    monoFont: typeof source.monoFont === "string"
      ? source.monoFont.replace(/["';{}<>]/gu, "").trim().slice(0, 120)
      : fallback.monoFont ?? "",
    canvasColor,
    windowTransparency: normalizeWindowTransparency(source.windowTransparency ?? fallback.windowTransparency),
    canvasBackground,
    homeAvatarWallpaper: isWallpaperId(source.homeAvatarWallpaper) ? source.homeAvatarWallpaper : null,
    homeClockWallpaper: isWallpaperId(source.homeClockWallpaper) ? source.homeClockWallpaper : null,
    homeClockBackgroundBrightness: typeof source.homeClockBackgroundBrightness === "number" && Number.isFinite(source.homeClockBackgroundBrightness)
      ? Math.min(100, Math.max(10, source.homeClockBackgroundBrightness)) : fallback.homeClockBackgroundBrightness ?? 100,
    homeClockBackgroundContrast: typeof source.homeClockBackgroundContrast === "number" && Number.isFinite(source.homeClockBackgroundContrast)
      ? Math.min(200, Math.max(0, source.homeClockBackgroundContrast)) : fallback.homeClockBackgroundContrast ?? 100,
    homeTime: normalizeHomeTime(source.homeTime),
    homeClockDesign: source.homeClockDesign === "new"
      ? "new"
      : source.homeClockDesign === "classic"
        ? "classic"
        : fallback.homeClockDesign ?? "new",
    duoCursorDesign: normalizeDuoCursorDesign(source.duoCursorDesign),
    duoCursorNickname: normalizeDuoCursorNickname(source.duoCursorNickname),
    appearanceFont: source.appearanceFont === "mono" || source.appearanceFont === "serif" ? source.appearanceFont : "default",
    homeClockFont: ["mono", "sans", "serif", "pixel"].includes(source.homeClockFont as string) ? source.homeClockFont as AppSettings["homeClockFont"] : "mono",
    canvasBackgroundPaused: typeof source.canvasBackgroundPaused === "boolean" ? source.canvasBackgroundPaused : fallback.canvasBackgroundPaused ?? false,
    canvasBackgroundFit: source.canvasBackgroundFit === "cover" || source.canvasBackgroundFit === "contain" ? source.canvasBackgroundFit : fallback.canvasBackgroundFit ?? "cover",
    pattern: PATTERNS.has(source.pattern as CanvasPatternId)
      ? source.pattern as CanvasPatternId
      : fallback.pattern,
    terminalBackground: isTerminalBackgroundId(source.terminalBackground)
      ? source.terminalBackground : fallback.terminalBackground ?? "none",
    terminalBackgroundBrightness: typeof source.terminalBackgroundBrightness === "number" && Number.isFinite(source.terminalBackgroundBrightness)
      ? Math.min(100, Math.max(10, source.terminalBackgroundBrightness)) : fallback.terminalBackgroundBrightness ?? 45,
    terminalBackgroundContrast: typeof source.terminalBackgroundContrast === "number" && Number.isFinite(source.terminalBackgroundContrast)
      ? Math.min(200, Math.max(0, source.terminalBackgroundContrast)) : fallback.terminalBackgroundContrast ?? 100,
    terminalBackgroundSaturation: typeof source.terminalBackgroundSaturation === "number" && Number.isFinite(source.terminalBackgroundSaturation)
      ? Math.min(200, Math.max(0, source.terminalBackgroundSaturation)) : fallback.terminalBackgroundSaturation ?? 100,
    terminalBackgroundPaused: typeof source.terminalBackgroundPaused === "boolean"
      ? source.terminalBackgroundPaused : fallback.terminalBackgroundPaused ?? false,
    terminalBackgroundSpeed: typeof source.terminalBackgroundSpeed === "number" && Number.isFinite(source.terminalBackgroundSpeed)
      ? Math.min(2, Math.max(0.25, source.terminalBackgroundSpeed)) : fallback.terminalBackgroundSpeed ?? 1,
    terminalBackgroundScale: typeof source.terminalBackgroundScale === "number" && Number.isFinite(source.terminalBackgroundScale)
      ? Math.min(300, Math.max(25, source.terminalBackgroundScale)) : fallback.terminalBackgroundScale ?? 100,
    terminalBackgroundOffsetX: typeof source.terminalBackgroundOffsetX === "number" && Number.isFinite(source.terminalBackgroundOffsetX)
      ? Math.min(50, Math.max(-50, source.terminalBackgroundOffsetX)) : fallback.terminalBackgroundOffsetX ?? 0,
    terminalBackgroundOffsetY: typeof source.terminalBackgroundOffsetY === "number" && Number.isFinite(source.terminalBackgroundOffsetY)
      ? Math.min(50, Math.max(-50, source.terminalBackgroundOffsetY)) : fallback.terminalBackgroundOffsetY ?? 0,
    terminalBackgroundReadability: typeof source.terminalBackgroundReadability === "boolean"
      ? source.terminalBackgroundReadability : fallback.terminalBackgroundReadability ?? true,
    terminalBackgroundReadabilityStrength: typeof source.terminalBackgroundReadabilityStrength === "number" && Number.isFinite(source.terminalBackgroundReadabilityStrength)
      ? Math.min(100, Math.max(0, source.terminalBackgroundReadabilityStrength)) : fallback.terminalBackgroundReadabilityStrength ?? 86,
    terminalBackgroundPauseOnOutput: typeof source.terminalBackgroundPauseOnOutput === "boolean"
      ? source.terminalBackgroundPauseOnOutput : fallback.terminalBackgroundPauseOnOutput ?? false,
    terminalBackgroundFocusDimming: typeof source.terminalBackgroundFocusDimming === "boolean"
      ? source.terminalBackgroundFocusDimming : fallback.terminalBackgroundFocusDimming ?? false,
    terminalBackgroundSynchronized: typeof source.terminalBackgroundSynchronized === "boolean"
      ? source.terminalBackgroundSynchronized : fallback.terminalBackgroundSynchronized ?? false,
    terminalBackgroundPauseInactive: typeof source.terminalBackgroundPauseInactive === "boolean"
      ? source.terminalBackgroundPauseInactive : fallback.terminalBackgroundPauseInactive ?? false,
    terminalBackgroundOverrides: normalizeBackgroundOverrides(source.terminalBackgroundOverrides ?? fallback.terminalBackgroundOverrides),
    terminalBackgroundPresets: normalizeBackgroundPresets(source.terminalBackgroundPresets ?? fallback.terminalBackgroundPresets),
    terminalBackgroundFavorites: Array.isArray(source.terminalBackgroundFavorites)
      ? [...new Set(source.terminalBackgroundFavorites.filter((id: unknown): id is Exclude<AppSettings["terminalBackground"], "none"> =>
        isTerminalBackgroundId(id) && id !== "none"))]
      : fallback.terminalBackgroundFavorites ?? [],
    terminalBackgroundDeleted: Array.isArray(source.terminalBackgroundDeleted)
      ? source.terminalBackgroundDeleted.filter((id: unknown): id is string => typeof id === "string")
      : fallback.terminalBackgroundDeleted ?? [],
    terminalBorderSkin: isTerminalBorderSkinId(source.terminalBorderSkin)
      ? source.terminalBorderSkin as TerminalBorderSkinId
      : fallback.terminalBorderSkin,
    terminalSkinDetail: source.terminalSkinDetail === "minimal" || source.terminalSkinDetail === "detailed"
      ? source.terminalSkinDetail as PixelSkinPreferredDetail
      : fallback.terminalSkinDetail,
    terminalSkinAnimationEnabled: typeof source.terminalSkinAnimationEnabled === "boolean"
      ? source.terminalSkinAnimationEnabled
      : fallback.terminalSkinAnimationEnabled,
    appSkin: APP_SKINS.has(source.appSkin as AppSkinId)
      ? source.appSkin as AppSkinId
      : fallback.appSkin,
    snapToGrid: typeof source.snapToGrid === "boolean" ? source.snapToGrid : fallback.snapToGrid,
    copyOnSelect: typeof source.copyOnSelect === "boolean" ? source.copyOnSelect : fallback.copyOnSelect,
    terminalEngine: TERMINAL_ENGINES.has(source.terminalEngine as TerminalEngineId)
      ? source.terminalEngine as TerminalEngineId
      : fallback.terminalEngine,
    terminalLinkOpenMode: TERMINAL_LINK_OPEN_MODES.has(source.terminalLinkOpenMode as TerminalLinkOpenMode)
      ? source.terminalLinkOpenMode as TerminalLinkOpenMode
      : fallback.terminalLinkOpenMode,
    invertTerminalWheel: typeof source.invertTerminalWheel === "boolean"
      ? source.invertTerminalWheel
      : fallback.invertTerminalWheel ?? false,
    invertCanvasWheel: typeof source.invertCanvasWheel === "boolean"
      ? source.invertCanvasWheel
      : fallback.invertCanvasWheel ?? false,
    edgePan: typeof source.edgePan === "boolean" ? source.edgePan : fallback.edgePan,
    edgePanSpeed: EDGE_PAN_SPEEDS.has(source.edgePanSpeed as EdgePanSpeed)
      ? source.edgePanSpeed as EdgePanSpeed
      : fallback.edgePanSpeed,
    zoomSensitivity: ZOOM_SENSITIVITIES.has(source.zoomSensitivity as ZoomSensitivity)
      ? source.zoomSensitivity as ZoomSensitivity
      : fallback.zoomSensitivity,
    useScrollWheelToZoom: typeof source.useScrollWheelToZoom === "boolean"
      ? source.useScrollWheelToZoom
      : fallback.useScrollWheelToZoom,
    canvasWheelCaptureMode: wheelCapture.mode,
    canvasWheelOverride: wheelCapture.binding,
    canvasNavigationOverride,
    focusActivation: FOCUS_ACTIVATIONS.has(source.focusActivation as FocusActivation)
      ? source.focusActivation as FocusActivation
      : fallback.focusActivation,
    hoverFocus: typeof source.hoverFocus === "boolean" ? source.hoverFocus : fallback.hoverFocus,
    hoverFocusSpeed: EDGE_PAN_SPEEDS.has(source.hoverFocusSpeed as EdgePanSpeed)
      ? source.hoverFocusSpeed as EdgePanSpeed
      : fallback.hoverFocusSpeed,
    showShortcutHints: typeof source.showShortcutHints === "boolean"
      ? source.showShortcutHints
      : fallback.showShortcutHints,
    minimapPlacement: normalizeCanvasOverlayPlacement(source.minimapPlacement, fallback.minimapPlacement),
    minimapInteractionMode: MINIMAP_INTERACTION_MODES.has(
      source.minimapInteractionMode as MinimapInteractionMode
    )
      ? source.minimapInteractionMode as MinimapInteractionMode
      : fallback.minimapInteractionMode,
    shortcutHintsPlacement: normalizeCanvasOverlayPlacement(
      source.shortcutHintsPlacement,
      fallback.shortcutHintsPlacement
    ),
    canvasControlsPlacement: normalizeCanvasOverlayPlacement(
      source.canvasControlsPlacement,
      fallback.canvasControlsPlacement
    ),
    shortcuts,
    keyboardPreset: ["macos", "windows", "linux", "custom"].includes(String(source.keyboardPreset))
      ? source.keyboardPreset as AppSettings["keyboardPreset"]
      : source.shortcuts ? "custom" : fallback.keyboardPreset,
    mediaPath,
    mediaFit: MEDIA_FITS.has(source.mediaFit as MediaFit) ? source.mediaFit as MediaFit : fallback.mediaFit,
    lastDirectory: typeof source.lastDirectory === "string" && source.lastDirectory.length > 0
      ? source.lastDirectory
      : fallback.lastDirectory,
    projectHistory: normalizeProjectHistory(source.projectHistory ?? fallback.projectHistory, projectPlatform),
    lastHermesProfile: isValidHermesProfileName(source.lastHermesProfile)
      ? source.lastHermesProfile
      : fallback.lastHermesProfile,
    acknowledgedDangerousProfiles: [...new Set(acknowledged)],
  apiProfiles: normalizeApiProfiles(source.apiProfiles, fallback.apiProfiles ?? []),
    homeGridSize,
    homeLayout,
    canvasRegions,
    stickyNotes,
    pluginCanvas,
    fileCards,
    browserCanvas,
    browserSitePermissions: normalizeBrowserSitePermissions(source.browserSitePermissions),
    browserAgentAccess: typeof source.browserAgentAccess === "boolean"
      ? source.browserAgentAccess
      : fallback.browserAgentAccess,
    browserShowAgentPresence: typeof source.browserShowAgentPresence === "boolean"
      ? source.browserShowAgentPresence
      : fallback.browserShowAgentPresence,
    browserRestoreTabs: typeof source.browserRestoreTabs === "boolean"
      ? source.browserRestoreTabs
      : fallback.browserRestoreTabs,
    browserPauseHiddenTabs: typeof source.browserPauseHiddenTabs === "boolean"
      ? source.browserPauseHiddenTabs
      : fallback.browserPauseHiddenTabs,
    browserOverlapSnapshotFps: isBrowserOverlapSnapshotFps(source.browserOverlapSnapshotFps)
      ? source.browserOverlapSnapshotFps
      : fallback.browserOverlapSnapshotFps ?? DEFAULT_BROWSER_OVERLAP_SNAPSHOT_FPS,
    attentionNotifications: typeof source.attentionNotifications === "boolean"
      ? source.attentionNotifications
      : fallback.attentionNotifications,
    attentionQueueVisible: typeof source.attentionQueueVisible === "boolean"
      ? source.attentionQueueVisible
      : fallback.attentionQueueVisible,
    attentionQueuePlacement: normalizeCanvasOverlayPlacement(
      source.attentionQueuePlacement,
      fallback.attentionQueuePlacement
    ),
    agentChatHistoryVisible: typeof source.agentChatHistoryVisible === "boolean"
      ? source.agentChatHistoryVisible
      : fallback.agentChatHistoryVisible ?? false,
    agentChatHistoryPlacement: normalizeCanvasOverlayPlacement(
      source.agentChatHistoryPlacement,
      fallback.agentChatHistoryPlacement ?? "top-left"
    ),
    agentChatHistoryExpandMode: source.agentChatHistoryExpandMode === "hover" || source.agentChatHistoryExpandMode === "click"
      ? source.agentChatHistoryExpandMode
      : fallback.agentChatHistoryExpandMode ?? "click",
    agentChatHistorySearchAgents: source.agentChatHistorySearchAgents === "current" || source.agentChatHistorySearchAgents === "all"
      ? source.agentChatHistorySearchAgents
      : fallback.agentChatHistorySearchAgents ?? "current",
    agentChatHistorySearchSessions: source.agentChatHistorySearchSessions === "filtered" || source.agentChatHistorySearchSessions === "all"
      ? source.agentChatHistorySearchSessions
      : fallback.agentChatHistorySearchSessions ?? "filtered",
    // Never inferred from anything else: only an explicit boolean turns the endpoint on.
    agentControlEnabled: typeof source.agentControlEnabled === "boolean"
      ? source.agentControlEnabled
      : fallback.agentControlEnabled ?? false,
    // Preserve explicit choices; new profiles opt in to isolation.
    agentIsolation: source.agentIsolation === "off" || source.agentIsolation === "on"
      ? source.agentIsolation
      : fallback.agentIsolation ?? "off",
    orchestrationMaxDepth: boundedInteger(source.orchestrationMaxDepth, 1, MAX_ORCHESTRATION_DEPTH,
      fallback.orchestrationMaxDepth ?? DEFAULT_ORCHESTRATION_MAX_DEPTH),
    orchestrationMaxSubagents: boundedInteger(source.orchestrationMaxSubagents, 1, MAX_ORCHESTRATION_SUBAGENTS,
      fallback.orchestrationMaxSubagents ?? DEFAULT_ORCHESTRATION_MAX_SUBAGENTS),
    // Bypass (YOLO) is never a default: it is chosen per launch and acknowledged.
    defaultLaunchProfile: isDefaultLaunchProfile(source.defaultLaunchProfile)
      ? source.defaultLaunchProfile
      : isDefaultLaunchProfile(fallback.defaultLaunchProfile) ? fallback.defaultLaunchProfile : "auto",
    defaultLaunchProfiles,
    agentAccountProfiles: normalizeAgentAccountProfiles(source.agentAccountProfiles ?? fallback.agentAccountProfiles),
    providerCliOverrides,
    containerTargets: normalizeContainerTargets(source.containerTargets ?? fallback.containerTargets)
  };
}

function normalizeProviderCliOverrides(
  candidate: unknown,
  fallback: Partial<Record<AgentProviderId, string>>
): Partial<Record<AgentProviderId, string>> {
  if (candidate === undefined) return { ...fallback };
  if (!candidate || typeof candidate !== "object" || Array.isArray(candidate)) return {};

  const source = candidate as Record<string, unknown>;
  const result: Partial<Record<AgentProviderId, string>> = {};
  for (const provider of AGENT_PROVIDERS) {
    const raw = source[provider];
    if (typeof raw !== "string") continue;
    const trimmed = raw.trim();
    if (trimmed.length > 0 && trimmed.length <= 1024) {
      result[provider] = trimmed;
    }
  }
  return result;
}

function normalizeDefaultLaunchProfiles(
  candidate: unknown,
  fallback: Partial<Record<AgentProviderId, DefaultLaunchProfile>>
): Partial<Record<AgentProviderId, DefaultLaunchProfile>> {
  if (candidate === undefined) return { ...fallback };
  if (!candidate || typeof candidate !== "object" || Array.isArray(candidate)) return {};

  const source = candidate as Record<string, unknown>;
  const normalized: Partial<Record<AgentProviderId, DefaultLaunchProfile>> = {};
  for (const provider of AGENT_PROVIDERS) {
    if (!Object.hasOwn(source, provider)) continue;
    const profile = source[provider];
    if (isDefaultLaunchProfile(profile)) normalized[provider] = profile;
  }
  return normalized;
}

export function normalizeCanvasLauncherItems(
  candidate: unknown,
  fallback: readonly CanvasLauncherItemId[] = DEFAULT_CANVAS_LAUNCHER_ITEMS
): CanvasLauncherItemId[] {
  if (!Array.isArray(candidate)) return [...fallback];
  const result: CanvasLauncherItemId[] = [];
  for (const item of candidate) {
    if (typeof item !== "string" || !CANVAS_LAUNCHER_ITEM_SET.has(item as CanvasLauncherItemId)) continue;
    if (!result.includes(item as CanvasLauncherItemId)) result.push(item as CanvasLauncherItemId);
  }
  return result.length > 0 ? result : [...fallback];
}

export function normalizeRadialLauncherItems(
  candidate: unknown,
  fallback: readonly RadialLauncherItemId[] = DEFAULT_RADIAL_LAUNCHER_ITEMS
): RadialLauncherItemId[] {
  if (!Array.isArray(candidate)) return [...fallback];
  const result: RadialLauncherItemId[] = [];
  for (const item of candidate) {
    if (typeof item !== "string" || !RADIAL_LAUNCHER_ITEM_SET.has(item as RadialLauncherItemId)) continue;
    if (!result.includes(item as RadialLauncherItemId)) result.push(item as RadialLauncherItemId);
    if (result.length === 8) break;
  }
  return result.length > 0 ? result : [...fallback];
}

export function normalizeUiScale(candidate: unknown, fallback = DEFAULT_UI_SCALE): number {
  if (typeof candidate !== "number" || !Number.isFinite(candidate)) return fallback;
  const stepped = Math.round(candidate / UI_SCALE_STEP) * UI_SCALE_STEP;
  return Number(Math.min(UI_SCALE_MAX, Math.max(UI_SCALE_MIN, stepped)).toFixed(2));
}

function normalizeCanvasOverlayPlacement(
  candidate: unknown,
  fallback: CanvasOverlayPlacement
): CanvasOverlayPlacement {
  return CANVAS_OVERLAY_PLACEMENTS.has(candidate as CanvasOverlayPlacement)
    ? candidate as CanvasOverlayPlacement
    : fallback;
}

function normalizeHomeAccentColors(candidate: unknown, fallback: HomeAccentColors): HomeAccentColors {
  const source = candidate && typeof candidate === "object" && !Array.isArray(candidate)
    ? candidate as Partial<HomeAccentColors>
    : {};
  return {
    clock: normalizeHexColor(source.clock, fallback.clock),
    launcher: normalizeHexColor(source.launcher, fallback.launcher),
    browser: normalizeHexColor(source.browser, fallback.browser),
    settings: normalizeHexColor(source.settings, fallback.settings),
    media: normalizeHexColor(source.media, fallback.media)
  };
}

function normalizeAgentProviderSelection(
  candidate: unknown,
  fallback: AgentProviderId[]
): AgentProviderId[] {
  if (!Array.isArray(candidate)) return [...fallback];
  const selected = new Set(candidate.filter((provider): provider is AgentProviderId => (
    typeof provider === "string" && AGENT_PROVIDER_SET.has(provider as AgentProviderId)
  )));
  return AGENT_PROVIDERS.filter((provider) => selected.has(provider));
}

function normalizeLimitProviderSelection(
  candidate: unknown,
  fallback: LimitProviderId[]
): LimitProviderId[] {
  if (!Array.isArray(candidate)) return [...fallback];
  const selected = new Set(candidate.filter((provider): provider is LimitProviderId => (
    typeof provider === "string" && LIMIT_PROVIDER_SET.has(provider as LimitProviderId)
  )));
  return LIMIT_PROVIDERS.filter((provider) => selected.has(provider));
}

function normalizeHexColor(candidate: unknown, fallback: string): string {
  return typeof candidate === "string" && /^#[0-9A-F]{6}$/i.test(candidate)
    ? candidate.toUpperCase()
    : fallback;
}

function normalizeCanvasWheelCapture(
  source: Partial<AppSettings> & { zoomOverApplications?: unknown },
  fallback: AppSettings,
  platform: CanvasNavigationPlatform,
  actionShortcuts: readonly string[]
): { mode: CanvasWheelCaptureMode; binding: string | null } {
  const hasMode = Object.hasOwn(source, "canvasWheelCaptureMode");
  const requestedMode = CANVAS_WHEEL_CAPTURE_MODES.has(source.canvasWheelCaptureMode as CanvasWheelCaptureMode)
    ? source.canvasWheelCaptureMode as CanvasWheelCaptureMode
    : null;
  const hasBinding = Object.hasOwn(source, "canvasWheelOverride");
  const rawBinding = source.canvasWheelOverride;
  const normalizedSourceBinding = rawBinding === null || rawBinding === undefined
    ? null
    : normalizeCanvasOverrideBinding(rawBinding, actionShortcuts);
  const invalidSourceBinding = hasBinding && rawBinding !== null && rawBinding !== undefined
    && normalizedSourceBinding === null;

  if (hasMode && requestedMode !== null) {
    const binding = hasBinding ? normalizedSourceBinding : fallback.canvasWheelOverride;
    if (requestedMode === "key" && binding === null) return { mode: "off", binding: null };
    return { mode: requestedMode, binding };
  }

  if (typeof source.zoomOverApplications === "boolean") {
    if (source.zoomOverApplications) {
      return {
        mode: "always",
        binding: normalizedSourceBinding ?? defaultCanvasWheelBinding(platform)
      };
    }
    return normalizedSourceBinding === null
      ? { mode: "off", binding: null }
      : { mode: "key", binding: normalizedSourceBinding };
  }

  if (invalidSourceBinding) return { mode: "off", binding: null };
  const binding = normalizedSourceBinding ?? fallback.canvasWheelOverride ?? defaultCanvasWheelBinding(platform);
  const mode = requestedMode ?? fallback.canvasWheelCaptureMode;
  return mode === "key" && binding === null
    ? { mode: "off", binding: null }
    : { mode, binding };
}

export function normalizeHomeLayout(
  candidate: unknown,
  fallback: readonly HomeWidgetPlacement[] = DEFAULT_HOME_LAYOUT,
  gridSize: HomeGridSize = DEFAULT_HOME_GRID_SIZE
): HomeWidgetPlacement[] {
  if (!Array.isArray(candidate)) return fallback.map((placement) => structuredClone(placement));

  const placements: HomeWidgetPlacement[] = [];
  const widgetIds = new Set<string>();
  for (const value of candidate.slice(0, 64)) {
    if (!value || typeof value !== "object") continue;
    const source = value as Partial<HomeWidgetPlacement>;
    if (!isWidgetId(source.widgetId) || widgetIds.has(source.widgetId)) continue;
    if (![source.column, source.row, source.columnSpan, source.rowSpan].every(Number.isInteger)) continue;

    const placement: HomeWidgetPlacement = {
      widgetId: source.widgetId,
      column: source.column!,
      row: source.row!,
      columnSpan: source.columnSpan!,
      rowSpan: source.rowSpan!
    };
    if (!isPlacementInsideGrid(placement, gridSize) || placements.some((current) => placementsOverlap(current, placement))) {
      continue;
    }
    placements.push(placement);
    widgetIds.add(placement.widgetId);
  }

  const settingsPlacement = placements.find((placement) => placement.widgetId === "core.settings");
  if (!settingsPlacement) {
    const defaultSettings = DEFAULT_HOME_LAYOUT.find((placement) => placement.widgetId === "core.settings")!;
    const withoutCollision = placements.filter((placement) => !placementsOverlap(placement, defaultSettings));
    return [...withoutCollision, structuredClone(defaultSettings)];
  }
  return placements;
}

export function normalizeHomeGridSize(
  candidate: unknown,
  fallback: HomeGridSize = DEFAULT_HOME_GRID_SIZE
): HomeGridSize {
  if (!candidate || typeof candidate !== "object") return { ...fallback };
  const source = candidate as Partial<HomeGridSize>;
  if (!Number.isInteger(source.columns) || !Number.isInteger(source.rows)) return { ...fallback };
  return {
    columns: clamp(source.columns!, HOME_GRID_MIN_COLUMNS, HOME_GRID_MAX_COLUMNS),
    rows: clamp(source.rows!, HOME_GRID_MIN_ROWS, HOME_GRID_MAX_ROWS)
  };
}

function normalizePluginCanvas(candidate: unknown, fallback: readonly PluginCanvasInstance[]): PluginCanvasInstance[] {
  if (!Array.isArray(candidate)) return fallback.map((instance) => structuredClone(instance));

  const instances: PluginCanvasInstance[] = [];
  const ids = new Set<string>();
  for (const value of candidate.slice(0, 64)) {
    if (!value || typeof value !== "object") continue;
    const source = value as Partial<PluginCanvasInstance>;
    if (!isInstanceId(source.id) || ids.has(source.id)) continue;
    if (!isPluginId(source.pluginId) || !isContributionId(source.contributionId)) continue;
    if (typeof source.title !== "string" || source.title.trim().length === 0) continue;
    if (!isFinitePoint(source.position) || !isFiniteSize(source.size)) continue;
    instances.push({
      id: source.id,
      pluginId: source.pluginId,
      contributionId: source.contributionId,
      title: source.title.trim().slice(0, 80),
      position: { x: source.position.x, y: source.position.y },
      size: {
        width: clamp(source.size.width, 128, 1_600),
        height: clamp(source.size.height, 140, 1_100)
      }
    });
    ids.add(source.id);
  }
  return instances;
}

const MAX_FILE_CARDS = 64;
const MAX_FILE_CARD_EXPANDED_FOLDERS = 256;
const MAX_FILE_CARD_FOLDER_PATH = 4_096;
const MAX_FILE_CARD_RELATIVE_PATH = 1_024;

function normalizeFileRootReference(candidate: unknown): FileRootReference | null {
  if (!candidate || typeof candidate !== "object" || Array.isArray(candidate)) return null;
  const source = candidate as { rootType?: unknown; sessionId?: unknown; folderPath?: unknown };
  if (source.rootType === "folder") {
    // A folder root may retain its chosen canonical path so restore can
    // re-register it; it is validated and capped like the card-level path.
    const folderPath = typeof source.folderPath === "string"
      && source.folderPath.length > 0
      && source.folderPath.length <= MAX_FILE_CARD_FOLDER_PATH
      ? source.folderPath
      : undefined;
    return folderPath ? { rootType: "folder", folderPath } : { rootType: "folder" };
  }
  if (source.rootType !== "session") return null;
  return typeof source.sessionId === "string" && source.sessionId.length > 0 && source.sessionId.length <= 80
    ? { rootType: "session", sessionId: source.sessionId }
    : null;
}

// Invalid cards are dropped rather than repaired: a card whose root or bounds
// no longer validate must not silently point at an unrelated location.
export function normalizeFileCards(
  candidate: unknown,
  fallback: readonly FileCard[] = []
): FileCard[] {
  if (!Array.isArray(candidate)) return fallback.map((card) => structuredClone(card));

  const cards: FileCard[] = [];
  const ids = new Set<string>();
  for (const value of candidate.slice(0, MAX_FILE_CARDS)) {
    if (!value || typeof value !== "object" || Array.isArray(value)) continue;
    const source = value as Partial<FileCard>;
    if (!isInstanceId(source.id) || ids.has(source.id)) continue;
    const root = normalizeFileRootReference(source.root);
    if (!root) continue;
    if (!isFinitePoint(source.position) || !isFiniteSize(source.size)) continue;
    const label = typeof source.label === "string" && source.label.trim().length > 0
      ? source.label.trim().slice(0, 80)
      : null;
    const folderPath = root.rootType === "folder"
      && typeof source.folderPath === "string"
      && source.folderPath.length > 0
      && source.folderPath.length <= MAX_FILE_CARD_FOLDER_PATH
      ? source.folderPath
      : null;
    const activeFile = typeof source.activeFile === "string"
      && source.activeFile.length > 0
      && source.activeFile.length <= MAX_FILE_CARD_RELATIVE_PATH
      ? source.activeFile
      : null;
    const expandedFolders = Array.isArray(source.expandedFolders)
      ? source.expandedFolders
        .filter((entry): entry is string => typeof entry === "string"
          && entry.length > 0
          && entry.length <= MAX_FILE_CARD_RELATIVE_PATH)
        .slice(0, MAX_FILE_CARD_EXPANDED_FOLDERS)
      : [];
    cards.push({
      id: source.id,
      root,
      label,
      folderPath,
      activeFile,
      expandedFolders,
      position: { x: source.position.x, y: source.position.y },
      size: {
        // Older settings and presets can store cards smaller than the current resize handles allow.
        width: clamp(source.size.width, 240, FILE_CARD_MAX_SIZE.width),
        height: clamp(source.size.height, 140, FILE_CARD_MAX_SIZE.height)
      }
    });
    ids.add(source.id);
  }
  return cards;
}

function normalizeCanvasRegions(
  candidate: unknown,
  fallback: readonly CanvasRegion[] = []
): CanvasRegion[] {
  if (!Array.isArray(candidate)) return fallback.map((region) => structuredClone(region));

  const regions: CanvasRegion[] = [];
  const ids = new Set<string>();
  for (const value of candidate.slice(0, 32)) {
    if (!value || typeof value !== "object") continue;
    const source = value as Partial<CanvasRegion>;
    if (!isInstanceId(source.id) || ids.has(source.id)) continue;
    if (typeof source.title !== "string" || source.title.trim().length === 0) continue;
    if (!isFinitePoint(source.position) || !isFiniteSize(source.size)) continue;
    if (typeof source.color !== "string" || !/^#[0-9A-F]{6}$/i.test(source.color)) continue;
    regions.push({
      id: source.id,
      title: source.title.trim().slice(0, 80),
      color: source.color.toUpperCase(),
      position: { x: source.position.x, y: source.position.y },
      size: {
        width: clamp(source.size.width, CANVAS_REGION_MIN_SIZE.width, CANVAS_REGION_MAX_SIZE.width),
        height: clamp(source.size.height, CANVAS_REGION_MIN_SIZE.height, CANVAS_REGION_MAX_SIZE.height)
      }
    });
    ids.add(source.id);
  }
  return regions;
}

// Adapted from @TroopJostle's sticky-note persistence work in PR #23.
export function normalizeStickyNotes(
  candidate: unknown,
  fallback: readonly StickyNote[] = []
): StickyNote[] {
  if (!Array.isArray(candidate)) return fallback.map((note) => structuredClone(note));

  const notes: StickyNote[] = [];
  const ids = new Set<string>();
  for (const value of candidate) {
    if (notes.length >= 128) break;
    if (!value || typeof value !== "object") continue;
    const source = value as Partial<StickyNote>;
    if (!isInstanceId(source.id) || ids.has(source.id)) continue;
    if (typeof source.text !== "string" || !isFinitePoint(source.position) || !isFiniteSize(source.size)) continue;
    notes.push({
      id: source.id,
      text: source.text.slice(0, 20_000),
      position: { x: source.position.x, y: source.position.y },
      size: {
        width: clamp(source.size.width, STICKY_NOTE_MIN_SIZE.width, STICKY_NOTE_MAX_SIZE.width),
        height: clamp(source.size.height, STICKY_NOTE_MIN_SIZE.height, STICKY_NOTE_MAX_SIZE.height)
      }
    });
    ids.add(source.id);
  }
  return notes;
}

function normalizeBrowserCanvas(candidate: unknown, fallback: BrowserCanvasState | null): BrowserCanvasState | null {
  if (candidate === null) return null;
  if (!candidate || typeof candidate !== "object") return fallback ? structuredClone(fallback) : null;
  const source = candidate as Partial<BrowserCanvasState>;
  if (!isFinitePoint(source.position) || !isFiniteSize(source.size)) {
    return fallback ? structuredClone(fallback) : null;
  }
  return {
    position: { x: source.position.x, y: source.position.y },
    size: {
      width: clamp(source.size.width, 560, 1_600),
      height: clamp(source.size.height, 380, 1_100)
    }
  };
}

function normalizeShortcuts(candidate: unknown, fallback: ShortcutBindings): ShortcutBindings {
  const source = candidate && typeof candidate === "object"
    ? candidate as Partial<ShortcutBindings>
    : {};
  const shortcuts = { ...fallback };
  for (const action of Object.keys(fallback) as Array<keyof ShortcutBindings>) {
    const binding = source[action];
    const keyboardOnly = !["home", "renameWindow", "closeWindow", "toggleFullscreen"].includes(action);
    if (isValidShortcut(binding) && !(keyboardOnly && binding.includes("Mouse"))) shortcuts[action] = binding;
    else if (binding === "" && !["codexSubmit", "codexNewline", "codexSelectAll"].includes(action)) shortcuts[action] = "";
  }

  const accepted: Array<keyof ShortcutBindings> = [];
  for (const action of Object.keys(shortcuts) as Array<keyof ShortcutBindings>) {
    if (!shortcuts[action]) continue;
    const conflict = accepted.some((other) => shortcutsShareContext(action, other)
      && shortcuts[action].toLowerCase() === shortcuts[other].toLowerCase());
    if (conflict) {
      // Preserve old customized actions; newly added defaults can be rebound in Settings.
      if (source[action] === undefined && !action.startsWith("codex")) shortcuts[action] = "";
      else return { ...fallback };
    } else accepted.push(action);
  }
  return shortcuts;
}

function isValidShortcut(value: unknown): value is string {
  if (typeof value !== "string" || value.length === 0 || value.length > 40) return false;
  const parts = value.split("+");
  if (parts.some((part) => part.length === 0) || new Set(parts).size !== parts.length) return false;
  const key = parts.at(-1);
  if (!key || parts.slice(0, -1).some((part) => !SHORTCUT_MODIFIERS.has(part))) return false;
  return /^[A-Z0-9]$/i.test(key)
    || /^F(?:[1-9]|1\d|2[0-4])$/.test(key)
    || /^Mouse[345]$/.test(key)
    || new Set([
      "Home", "End", "PageUp", "PageDown", "Space", "Enter", "Escape", "Tab",
      "ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight", "Delete", "Insert", "Backspace", "Comma"
    ]).has(key);
}

function isWidgetId(value: unknown): value is string {
  if (typeof value !== "string" || value.length > 160) return false;
  if (/^core\.(?:limits|sessions|clock|media|launcher|settings)$/.test(value)) return true;
  const match = value.match(/^plugin:([^:]+):([^:]+)$/);
  return Boolean(match && isPluginId(match[1]) && isContributionId(match[2]));
}

function isPluginId(value: unknown): value is string {
  return typeof value === "string"
    && value.length <= 80
    && /^[a-z0-9](?:[a-z0-9.-]*[a-z0-9])?$/.test(value);
}

function isContributionId(value: unknown): value is string {
  return typeof value === "string"
    && value.length <= 64
    && /^[a-z0-9](?:[a-z0-9._-]*[a-z0-9])?$/.test(value);
}

function isInstanceId(value: unknown): value is string {
  return typeof value === "string" && /^[a-zA-Z0-9._-]{1,80}$/.test(value);
}

function isFinitePoint(value: unknown): value is { x: number; y: number } {
  return Boolean(
    value
    && typeof value === "object"
    && "x" in value
    && "y" in value
    && Number.isFinite(value.x)
    && Number.isFinite(value.y)
  );
}

function isFiniteSize(value: unknown): value is { width: number; height: number } {
  return Boolean(
    value
    && typeof value === "object"
    && "width" in value
    && "height" in value
    && Number.isFinite(value.width)
    && Number.isFinite(value.height)
  );
}

function isPlacementInsideGrid(placement: HomeWidgetPlacement, gridSize: HomeGridSize): boolean {
  return placement.column >= 0
    && placement.row >= 0
    && placement.columnSpan > 0
    && placement.rowSpan > 0
    && placement.column + placement.columnSpan <= gridSize.columns
    && placement.row + placement.rowSpan <= gridSize.rows;
}

function placementsOverlap(left: HomeWidgetPlacement, right: HomeWidgetPlacement): boolean {
  return left.column < right.column + right.columnSpan
    && left.column + left.columnSpan > right.column
    && left.row < right.row + right.rowSpan
    && left.row + left.rowSpan > right.row;
}

function clamp(value: number, min: number, max: number): number {
  return Math.min(max, Math.max(min, value));
}

function isMissingFile(error: unknown): boolean {
  return Boolean(error && typeof error === "object" && "code" in error && error.code === "ENOENT");
}

/** Derive activation from the latest queued state; explicit visibility choices always win. */
function activateAccountProfileSelections(before: AppSettings, next: AppSettings, patch: Partial<AppSettings>): AppSettings {
  if (patch.agentAccountProfiles === undefined) return next;
  for (const profile of next.agentAccountProfiles) {
    const previous = before.agentAccountProfiles.find(candidate => candidate.id === profile.id && candidate.provider === profile.provider);
    if (profile.launcherEnabled && !previous?.launcherEnabled) {
      if (patch.homeLauncherProviders === undefined) next.homeLauncherProviders = AGENT_PROVIDERS.filter(id => id === profile.provider || next.homeLauncherProviders.includes(id));
      if (patch.canvasLauncherItems === undefined) next.canvasLauncherItems = CANVAS_LAUNCHER_ITEMS.filter(id => id === profile.provider || next.canvasLauncherItems.includes(id));
    }
    if (profile.limitsEnabled && !previous?.limitsEnabled && patch.homeLimitProviders === undefined) {
      next.homeLimitProviders = LIMIT_PROVIDERS.filter(id => id === profile.provider || next.homeLimitProviders.includes(id));
    }
  }
  return next;
}
