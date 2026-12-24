import type { AgentAccountProfile } from "../../../../shared/contracts";
import type { SettingsDestination } from "../settings/settingsNavigation";
import { lazy, Suspense, useEffect, useMemo, useRef, useState } from "react";
import type {
  AgentProviderId,
  AppSettings,
  HomeGridSize,
  HomeWidgetPlacement,
  InstalledPlugin,
  LimitsSnapshot,
  LocaleId,
  ProviderId,
  SessionSnapshot
} from "../../../../shared/contracts";
import {
  HOME_GRID_CELL_HEIGHT,
  HOME_GRID_CELL_WIDTH,
  HOME_GRID_GAP,
  HOME_GRID_MAX_COLUMNS,
  HOME_GRID_MAX_ROWS
} from "../../../../shared/contracts.ts";
import { ProviderIcon } from "../../components/ProviderIcon";
import { UiIcon } from "../../components/UiIcon";
import { t } from "../../lib/i18n";
import {
  PROVIDERS,
  resolveHomeLimitProviders
} from "../../lib/providers";
import { sessionStatusIcon, sessionStatusLabel } from "../../lib/sessionStatus";
import { sessionStatusTone } from "../../lib/sessionStatusTone";
import { scheduleMinuteTicks } from "./homeClockSchedule";
import { HomeClock } from "./HomeClock";
import { HomeMediaWidget } from "./HomeMediaWidget";
import { SessionFailureDetails, sessionFailureDetails } from "./SessionFailureDetails";
import { PluginFrame } from "../plugins/PluginFrame";
import type { PluginCanvasWheelInput } from "../plugins/pluginInputBridge";
import {
  HOME_GRID_COLUMN_STEP,
  HOME_GRID_ROW_STEP,
  homeGridPixelSize,
  isInsideHome,
  minimumHomeGridSize,
  resizeHomePlacement,
  type HomeResizeDirection,
  updateHomePlacement
} from "./homeLayout";
import {
  formatLimitDuration,
  formatResetCountdown,
  selectHomeModel,
  type HomeLimitReason,
  type HomeLimitRow,
  type LimitsLoadState
} from "./homeModel";
import { homeCanvasWidgetId } from "../workspace/canvasWidgetFocus";

const HomeLauncherDock = lazy(() => import("./HomeLauncherDock"));
const HomeWidgetControls = lazy(() => import("./HomeWidgetControls"));

interface HomeZoneProps {
  settings: AppSettings;
  mediaData: string | null;
  sessions: SessionSnapshot[];
  limits: LimitsSnapshot | null;
  limitAccountProfiles?: readonly Pick<AgentAccountProfile, "id" | "provider" | "name" | "limitsEnabled" | "executableOnly">[];
  limitsLoadState: LimitsLoadState;
  plugins: InstalledPlugin[];
  editing: boolean;
  onOpenSettings(target?: SettingsDestination): void;
  onOpenAgent(provider: AgentProviderId): void;
  onOpenContainers?(): void;
  onOpenTerminal(): void;
  onOpenBrowser(): void;
  onOpenExplorer(): void;
  onFocusSession(session: SessionSnapshot): void;
  onRequestMedia(): Promise<void>;
  onRemoveMedia(): Promise<void>;
  onSettingsChange(patch: Partial<AppSettings>): Promise<void>;
  onHomeTimeEditorPresenceChange?(present: boolean): void;
  onLayoutChange(layout: HomeWidgetPlacement[]): void;
  onGridSizeChange(gridSize: HomeGridSize): void;
  onPluginError(message: string): void;
  captureCanvasWheelOverWidgets: boolean;
  focusedWidgetId: string | null;
  onWidgetFocus(id: string): void;
  onWidgetHoverChange(id: string, active: boolean): void;
  onPluginCanvasWheel(event: PluginCanvasWheelInput): void;
}

interface LayoutPointerState {
  pointerId: number;
  mode: "move" | "resize";
  direction: HomeResizeDirection | null;
  startClient: { x: number; y: number };
  startPlacement: HomeWidgetPlacement;
  scale: { x: number; y: number };
}

interface GridPointerState {
  pointerId: number;
  startClient: { x: number; y: number };
  startGridSize: HomeGridSize;
  scale: { x: number; y: number };
}


export function HomeZone({
  settings,
  mediaData,
  sessions,
  limits,
  limitsLoadState,
  limitAccountProfiles = settings.agentAccountProfiles,
  plugins,
  editing,
  onOpenSettings,
  onOpenAgent,
  onOpenContainers,
  onOpenTerminal,
  onOpenBrowser,
  onOpenExplorer,
  onFocusSession,
  onRequestMedia,
  onSettingsChange,
  onHomeTimeEditorPresenceChange,
  onRemoveMedia,
  onLayoutChange,
  onGridSizeChange,
  onPluginError,
  captureCanvasWheelOverWidgets,
  focusedWidgetId,
  onWidgetFocus,
  onWidgetHoverChange,
  onPluginCanvasWheel
}: HomeZoneProps): React.JSX.Element {
  const locale = settings.locale;
  const limitProviders = resolveHomeLimitProviders(settings);
  const [now, setNow] = useState(() => new Date());
  const home = useMemo(
    () => selectHomeModel(sessions, limits, limitsLoadState, now.getTime(), limitProviders, limitAccountProfiles ?? []),
    [sessions, limits, limitsLoadState, now, settings.homeLimitProviders, limitAccountProfiles]
  );
  const homeElement = useRef<HTMLElement>(null);
  const layoutPointer = useRef<LayoutPointerState | null>(null);
  const gridPointer = useRef<GridPointerState | null>(null);
  const layoutRef = useRef(settings.homeLayout);
  const gridRef = useRef(settings.homeGridSize);
  const [draftLayout, setDraftLayout] = useState(settings.homeLayout);
  const [draftGridSize, setDraftGridSize] = useState(settings.homeGridSize);
  layoutRef.current = draftLayout;
  gridRef.current = draftGridSize;

  useEffect(() => {
    if (!layoutPointer.current) setDraftLayout(settings.homeLayout);
  }, [settings.homeLayout]);

  useEffect(() => {
    if (!gridPointer.current) setDraftGridSize(settings.homeGridSize);
  }, [settings.homeGridSize]);

  useEffect(() => scheduleMinuteTicks(() => setNow(new Date())), []);

  const startLayoutPointer = (
    event: React.PointerEvent<HTMLButtonElement>,
    placement: HomeWidgetPlacement,
    mode: LayoutPointerState["mode"],
    direction: HomeResizeDirection | null = null
  ): void => {
    const bounds = homeElement.current?.getBoundingClientRect();
    if (!bounds) return;
    event.preventDefault();
    event.stopPropagation();
    event.currentTarget.setPointerCapture(event.pointerId);
    layoutPointer.current = {
      pointerId: event.pointerId,
      mode,
      direction,
      startClient: { x: event.clientX, y: event.clientY },
      startPlacement: placement,
      scale: {
        x: bounds.width / homeGridPixelSize(gridRef.current).width,
        y: bounds.height / homeGridPixelSize(gridRef.current).height
      }
    };
  };

  const moveLayoutPointer = (event: React.PointerEvent<HTMLButtonElement>): void => {
    const state = layoutPointer.current;
    if (!state || state.pointerId !== event.pointerId) return;
    event.preventDefault();
    event.stopPropagation();
    const columnDelta = Math.round(
      (event.clientX - state.startClient.x) / (HOME_GRID_COLUMN_STEP * state.scale.x)
    );
    const rowDelta = Math.round(
      (event.clientY - state.startClient.y) / (HOME_GRID_ROW_STEP * state.scale.y)
    );
    const next = state.mode === "move"
      ? {
        ...state.startPlacement,
        column: state.startPlacement.column + columnDelta,
        row: state.startPlacement.row + rowDelta
      }
      : resizeHomePlacement(
        state.startPlacement,
        state.direction ?? "se",
        columnDelta,
        rowDelta
      );
    const updated = updateHomePlacement(
      layoutRef.current,
      next,
      gridRef.current,
      { allowOutside: true }
    );
    if (updated) {
      layoutRef.current = updated;
      setDraftLayout(updated);
      onLayoutChange(updated);
    }
  };

  const endLayoutPointer = (event: React.PointerEvent<HTMLButtonElement>): void => {
    if (layoutPointer.current?.pointerId !== event.pointerId) return;
    event.preventDefault();
    event.stopPropagation();
    layoutPointer.current = null;
    onLayoutChange(layoutRef.current);
  };

  const startGridPointer = (event: React.PointerEvent<HTMLButtonElement>): void => {
    const bounds = homeElement.current?.getBoundingClientRect();
    if (!bounds) return;
    event.preventDefault();
    event.stopPropagation();
    event.currentTarget.setPointerCapture(event.pointerId);
    const pixels = homeGridPixelSize(gridRef.current);
    gridPointer.current = {
      pointerId: event.pointerId,
      startClient: { x: event.clientX, y: event.clientY },
      startGridSize: gridRef.current,
      scale: { x: bounds.width / pixels.width, y: bounds.height / pixels.height }
    };
  };

  const moveGridPointer = (event: React.PointerEvent<HTMLButtonElement>): void => {
    const state = gridPointer.current;
    if (!state || state.pointerId !== event.pointerId) return;
    event.preventDefault();
    event.stopPropagation();
    const minimum = minimumHomeGridSize(layoutRef.current);
    const next = {
      columns: clamp(
        state.startGridSize.columns + Math.round(
          (event.clientX - state.startClient.x) / (HOME_GRID_COLUMN_STEP * state.scale.x)
        ),
        minimum.columns,
        HOME_GRID_MAX_COLUMNS
      ),
      rows: clamp(
        state.startGridSize.rows + Math.round(
          (event.clientY - state.startClient.y) / (HOME_GRID_ROW_STEP * state.scale.y)
        ),
        minimum.rows,
        HOME_GRID_MAX_ROWS
      )
    };
    gridRef.current = next;
    setDraftGridSize(next);
  };

  const endGridPointer = (event: React.PointerEvent<HTMLButtonElement>): void => {
    if (gridPointer.current?.pointerId !== event.pointerId) return;
    event.preventDefault();
    event.stopPropagation();
    gridPointer.current = null;
    onGridSizeChange(gridRef.current);
  };

  const openPluginLauncher = (provider: ProviderId): void => {
    if (provider === "terminal") onOpenTerminal();
    else onOpenAgent(provider);
  };

  const widgetContent = (widgetId: string): React.ReactNode => {
    if (widgetId === "core.limits") {
      return (
        <section
          className={`tile agent-overview limits-list ${home.limitRows.length >= 4 ? "limits-list--dense" : ""}${home.limitRows.some(row => row.accountProfileId) ? " limits-list--accounts" : ""}`}
          aria-label={t(locale, "modelLimits")}
          data-wheel-owner="local"
          data-canvas-wheel-priority="local"
          style={{ "--limit-rows": Math.max(home.limitRows.length, 1) } as React.CSSProperties}
        >
          {home.limitRows.length === 0 ? (
            <button type="button" className="limits-list__empty limits-settings-link"
              onClick={() => onOpenSettings({ section: "agents", label: "homeZoneAgentsAndLimits" })}>
              {t(locale, "noVisibleLimits")}
            </button>
          ) : home.limitRows.map((row) => (
            <LimitRow onOpenSettings={onOpenSettings} key={`${row.provider}:${row.accountProfileId ?? "default"}`} row={row} locale={locale} now={now.getTime()} />
          ))}
        </section>
      );
    }
    if (widgetId === "core.sessions") {
      return (
        <section
          className="tile usage-list"
          data-session-row-colors={settings.sessionRowColorMode}
          data-wheel-owner="local"
          data-canvas-wheel-priority="local"
          aria-label={t(locale, "activeSessions")}
        >
          {home.sessionRows.length === 0 ? (
            <div className="home-empty">{t(locale, "noActiveSessions")}</div>
          ) : home.sessionRows.map((session) => {
            const statusIcon = sessionStatusIcon(session.status);
            const failureDetails = sessionFailureDetails(session, locale);
            return (
              <div className="usage-row-wrap" key={session.id}>
                <button
                  className="usage-row"
                  data-session-tone={sessionStatusTone(session.status)}
                  type="button"
                  onClick={() => onFocusSession(session)}
                  aria-label={`${session.title}, ${sessionStatusLabel(locale, session.status, session.provider)}`}
                  title={failureDetails ? undefined : session.title}
                >
                  <ProviderIcon provider={session.provider} size="medium" />
                  <span className="usage-row__copy">
                    <strong>{sessionStatusLabel(locale, session.status, session.provider)}</strong>
                    <span>{session.title}</span>
                  </span>
                  {!failureDetails && statusIcon && <UiIcon name={statusIcon} size={24} />}
                </button>
                {failureDetails && (
                  <SessionFailureDetails details={failureDetails} locale={locale} />
                )}
              </div>
            );
          })}
        </section>
      );
    }
    if (widgetId === "core.clock") {
      return (
        <HomeClock
          locale={locale}
          now={now}
          settings={settings}
          sessions={sessions}
          onFocusSession={onFocusSession}
          onChange={onSettingsChange}
          onEditorPresenceChange={onHomeTimeEditorPresenceChange}
        />
      );
    }
    if (widgetId === "core.media") {
      return (
        <HomeMediaWidget
          locale={locale}
          wallpaperId={settings.homeAvatarWallpaper}
          dataUrl={mediaData}
          fit={settings.mediaFit}
          onRequestMedia={onRequestMedia}
          onRemoveMedia={onRemoveMedia}
        />
      );
    }
    if (widgetId === "core.launcher") return <Suspense fallback={<section className="tile launcher-dock" />}><HomeLauncherDock settings={settings}
      onOpenTerminal={onOpenTerminal} onOpenAgent={onOpenAgent} onOpenContainers={onOpenContainers} onOpenBrowser={onOpenBrowser} onOpenExplorer={onOpenExplorer} /></Suspense>;
    if (widgetId === "core.settings") {
      return (
        <button className="tile settings-button" type="button" onClick={() => onOpenSettings()} aria-label={t(locale, "settings")}>
          <UiIcon name="settings" size={48} />
        </button>
      );
    }

    const match = widgetId.match(/^plugin:([^:]+):([^:]+)$/);
    const plugin = match ? plugins.find((candidate) => candidate.manifest.id === match[1] && candidate.enabled) : null;
    const contribution = plugin?.manifest.contributions.find((candidate) => (
      candidate.id === match?.[2] && candidate.kind === "home-widget"
    ));
    if (plugin && contribution) {
      const canvasWidgetId = homeCanvasWidgetId(widgetId);
      return (
        <section className="tile plugin-widget">
          <PluginFrame
            key={plugin.selectedModules.join(",")}
            plugin={plugin}
            contribution={contribution}
            locale={locale}
            palette={settings.palette}
            sessions={sessions}
            limits={limits}
            captureCanvasWheelOverWidgets={captureCanvasWheelOverWidgets || focusedWidgetId !== canvasWidgetId}
            onCanvasWheel={onPluginCanvasWheel}
            onFocus={() => onWidgetFocus(canvasWidgetId)}
            onHoverChange={(active) => onWidgetHoverChange(canvasWidgetId, active)}
            onOpenLauncher={openPluginLauncher}
            onError={onPluginError}
          />
        </section>
      );
    }
    return editing ? <div className="tile plugin-widget plugin-widget--unavailable">{widgetId}</div> : null;
  };

  const homePixels = homeGridPixelSize(draftGridSize);

  return (
    <section
      ref={homeElement}
      className={`home-zone ${editing ? "home-zone--editing" : ""}`}
      aria-label={t(locale, "homeZone")}
      style={{
        width: homePixels.width,
        height: homePixels.height,
        gridTemplateColumns: `repeat(${draftGridSize.columns}, ${HOME_GRID_CELL_WIDTH}px)`,
        gridTemplateRows: `repeat(${draftGridSize.rows}, ${HOME_GRID_CELL_HEIGHT}px)`
      }}
    >
      {editing && (
        <>
          <span className="home-zone__boundary-label">
            {t(locale, "homeBoundary")} · {draftGridSize.columns} × {draftGridSize.rows}
          </span>
          <button
            className="home-zone__boundary-resize"
            type="button"
            data-interactive="true"
            aria-label={t(locale, "resizeHomeBoundary")}
            title={t(locale, "resizeHomeBoundary")}
            onPointerDown={startGridPointer}
            onPointerMove={moveGridPointer}
            onPointerUp={endGridPointer}
            onPointerCancel={endGridPointer}
          />
        </>
      )}
      {draftLayout.map((placement) => {
        const content = widgetContent(placement.widgetId);
        if (!content) return null;
        return (
          <div
            className={`home-widget-slot ${isInsideHome(placement, draftGridSize) ? "" : "home-widget-slot--outside"}`}
            data-interactive="true"
            data-canvas-widget-id={homeCanvasWidgetId(placement.widgetId)}
            data-canvas-widget-focusable={isFocusableHomeWidget(placement.widgetId, plugins) ? "true" : undefined}
            key={placement.widgetId}
            style={{
              left: placement.column * HOME_GRID_COLUMN_STEP,
              top: placement.row * HOME_GRID_ROW_STEP,
              width: placement.columnSpan * HOME_GRID_COLUMN_STEP - HOME_GRID_GAP,
              height: placement.rowSpan * HOME_GRID_ROW_STEP - HOME_GRID_GAP
            }}
          >
            {content}
            {editing && <Suspense fallback={null}><HomeWidgetControls placement={placement} layout={draftLayout} grid={draftGridSize} locale={locale}
              onLayout={updated => { layoutRef.current = updated; setDraftLayout(updated); onLayoutChange(updated); }}
              onStart={startLayoutPointer} onMove={moveLayoutPointer} onEnd={endLayoutPointer} /></Suspense>}

          </div>
        );
      })}
    </section>
  );
}

function isFocusableHomeWidget(widgetId: string, plugins: readonly InstalledPlugin[]): boolean {
  if (widgetId === "core.sessions") return true;
  if (!widgetId.startsWith("plugin:")) return false;
  const [, pluginId, contributionId] = widgetId.split(":");
  return plugins.some((plugin) => plugin.enabled
    && plugin.manifest.id === pluginId
    && plugin.manifest.contributions.some((contribution) => (
      contribution.id === contributionId && contribution.kind === "home-widget"
    )));
}


function LimitRow({ row, locale, now, onOpenSettings }: { row: HomeLimitRow; locale: LocaleId; now: number; onOpenSettings(target?: SettingsDestination): void }): React.JSX.Element {
  const providerLabel = PROVIDERS[row.provider].limitsLabel ?? PROVIDERS[row.provider].label;
  const meta = limitMeta(row, locale);
  const stateLabel = row.state === "loading"
    ? t(locale, "limitLoading")
    : row.state === "error"
      ? t(locale, "limitError")
      : row.state === "stale"
        ? t(locale, "limitStale")
        : row.state === "available"
          ? null
          : limitReasonLabel(row.reason, locale);
  const accessibleLabel = [
    providerLabel,
    row.accountProfileName,
    meta,
    stateLabel !== meta ? stateLabel : null
  ]
    .filter(Boolean)
    .join(", ");

  const multiBuckets = row.buckets && row.buckets.length > 1 ? row.buckets : null;

  return (
    <article className={`limit-row limit-row--${row.state}${multiBuckets ? " limit-row--multi" : ""}${row.accountProfileName ? " limit-row--account" : ""}`} aria-label={accessibleLabel} title={accessibleLabel}>
      <ProviderIcon provider={row.provider} size="medium" />
      {multiBuckets ? (
        <span className="limit-row__buckets">
          {row.accountProfileName && <span className="limit-row__account-label">{row.accountProfileName}</span>}
          {multiBuckets.map((bucket) => (
            <span className="limit-row__bucket" key={bucket.id}>
              <span className="limit-row__bucket-head">
                <span className="limit-row__bucket-name">{bucket.label}</span>
                <span className="limit-row__bucket-stats">
                  <strong className="limit-row__bucket-value">{formatPercent(bucket.window.usedPercent, locale)}</strong>
                  {bucket.window.resetsAt !== null && (
                    <span className="limit-row__bucket-countdown">{formatResetCountdown(bucket.window.resetsAt, now, locale)}</span>
                  )}
                </span>
              </span>
              <span className="limit-row__track" aria-hidden="true">
                <i className="limit-row__fill" style={{ width: `${bucket.window.usedPercent}%` }} />
              </span>
            </span>
          ))}
        </span>
      ) : row.window ? (
        <span className="limit-row__metric">
          {row.accountProfileName && <span className="limit-row__account-label">{row.accountProfileName}</span>}
          <span className="limit-row__summary">
            <span className="limit-row__share">
              <strong>{formatPercent(row.window.usedPercent, locale)}</strong>
              <span>{t(locale, "limitUsed")} · {limitLeft(row.window.usedPercent, locale)}</span>
            </span>
            <span className="limit-row__countdown">{formatResetCountdown(row.window.resetsAt, now, locale)}</span>
          </span>
          <span className="limit-row__track" aria-hidden="true">
            <i className="limit-row__fill" style={{ width: `${row.window.usedPercent}%` }} />
          </span>
        </span>
      ) : <span className="limit-row__empty">{row.accountProfileName && <span className="limit-row__account-label">{row.accountProfileName}</span>}{stateLabel}
        {row.state !== "loading" && <button type="button" className="limits-settings-link"
          onClick={() => onOpenSettings({ section: "agents", label: "homeZoneAgentsAndLimits" })}>
          {t(locale, "limitsSettingsPath")}
        </button>}
      </span>}
    </article>
  );
}

function limitMeta(row: HomeLimitRow, locale: LocaleId): string {
  if (row.state === "loading") return t(locale, "limitLoading");
  if (row.state === "error") return t(locale, "limitError");
  if (row.buckets && row.buckets.length > 1) {
    const parts = row.buckets.map((bucket) => {
      const items = [
        bucket.label,
        t(locale, "limitUsedPercent").replace("{percent}", formatPercent(bucket.window.usedPercent, locale)),
        limitLeft(bucket.window.usedPercent, locale),
        bucket.window.resetsAt !== null ? formatReset(bucket.window.resetsAt, locale) : null
      ].filter(Boolean);
      return items.join(" · ");
    });
    if (row.state === "stale") parts.push(limitReasonLabel(row.reason, locale));
    return parts.join(" | ");
  }
  if (!row.window) return limitReasonLabel(row.reason, locale);

  const details = [
    formatLimitDuration(row.window.windowMinutes, locale),
    t(locale, "limitUsedPercent").replace("{percent}", formatPercent(row.window.usedPercent, locale)),
    limitLeft(row.window.usedPercent, locale),
    formatReset(row.window.resetsAt, locale)
  ];
  if (row.state === "stale") {
    details.push(limitReasonLabel(row.reason, locale));
  }
  return details.filter(Boolean).join(" · ");
}

function formatReset(resetsAt: number, locale: LocaleId): string {
  const formatLocale = locale === "ru" ? "ru-RU" : "en-GB";
  const formatted = new Intl.DateTimeFormat(formatLocale, {
    day: "numeric",
    month: "short",
    hour: "2-digit",
    minute: "2-digit"
  }).format(resetsAt);
  return `${t(locale, "limitResetsAt")} ${formatted}`;
}

/** What is left of a window whose used share is `usedPercent` (both are always shown, never a bare percent). */
function limitLeft(usedPercent: number, locale: LocaleId): string {
  return t(locale, "limitLeftPercent").replace("{percent}", formatPercent(Math.max(0, 100 - usedPercent), locale));
}

function formatPercent(value: number, locale: LocaleId): string {
  return new Intl.NumberFormat(locale === "ru" ? "ru-RU" : "en-GB", {
    maximumFractionDigits: 1
  }).format(value) + "%";
}

function limitReasonLabel(reason: HomeLimitReason | null, locale: LocaleId): string {
  const key = reason === "cli-not-found"
    ? "limitCliNotFound"
    : reason === "not-authenticated"
      ? "limitNotAuthenticated"
      : reason === "session-expired"
        ? "limitSessionExpired"
      : reason === "subscription-required"
        ? "limitSubscriptionRequired"
      : reason === "unsupported-protocol"
        ? "limitUnsupported"
        : reason === "timeout"
          ? "limitTimeout"
        : reason === "rate-limited"
          ? "limitRateLimited"
        : reason === "api-profile"
          ? "limitApiProfile"
          : reason === "protocol-error"
            ? "limitProtocolError"
            : reason === "percentage-unavailable"
              ? "limitPercentageUnavailable"
              : reason === "reset-unavailable"
                ? "limitResetUnavailable"
              : reason === "refresh-error"
                ? "limitRefreshError"
                : "limitUnavailable";
  return t(locale, key);
}

function clamp(value: number, min: number, max: number): number {
  return Math.min(max, Math.max(min, value));
}
