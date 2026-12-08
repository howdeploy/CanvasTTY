import { useSyncExternalStore as useDuoStore } from "react";
import { duoWorkspace } from "../duo/duoWorkspaceRuntime";
import { lazy, memo, Suspense, useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import type { TerminalBackgroundId } from "../../../../shared/terminalBackground";

const AsciiTerminalBackground = lazy(() =>
  import("./AsciiTerminalBackground").then((m) => ({ default: m.AsciiTerminalBackground }))
);
import { SUMMARY_ZOOM, useCameraSelector, type CameraStore } from "../workspace/cameraStore";
import { FitAddon } from "@xterm/addon-fit";
import { SearchAddon } from "@xterm/addon-search";
import { WebLinksAddon } from "@xterm/addon-web-links";
import { WebglAddon } from "@xterm/addon-webgl";
import { drawTerminalWebglSnapshot } from "./terminalWebglFrames";
import { cacheTerminalRenderers } from "./terminalRendererCache";
import { GhosttyTerminalSurface } from "./ghostty/GhosttyTerminalSurface";
import { Terminal } from "@xterm/xterm";
import {
  INITIAL_TERMINAL_COLS,
  INITIAL_TERMINAL_ROWS
} from "../../../../shared/contracts";
import type {
  LocaleId,
  PaletteId,
  PluginCardActionEntry,
  PluginCardActionResult,
  Point,
  FocusActivation,
  SessionBounds,
  SessionSnapshot,
  TerminalPadding,
  Size,
  PixelSkinPreferredDetail,
  ShortcutBindings,
  TerminalBorderSkinId,
  TerminalEngineId
} from "../../../../shared/contracts";
import { usePluginCardDecorations } from "../plugins/cardDecorations";
import { ProviderIcon } from "../../components/ProviderIcon";
import { UiIcon } from "../../components/UiIcon";
import { t } from "../../lib/i18n";
import { PROFILE_LABELS, profileNoteKey } from "../../lib/launchProfiles";
import { matchesShortcut } from "../../lib/shortcuts";
import { GitRiskNotice } from "./GitRiskNotice";
import { isCustomTerminalBorderSkinId, terminalBorderSkinFallback } from "../../lib/skinStyles";
import { sessionStatusLabel } from "../../lib/sessionStatus";
import { attachTerminalMouseCoordinateAdapter, attachTerminalScrollbarCoordinateAdapter } from "./terminalMouseCoordinates";
import { attachTerminalCopyOnSelect } from "./terminalCopyOnSelect";
import {
  CODEX_SELECT_ALL_SEQUENCE,
  SHIFT_ENTER_SEQUENCE,
  codexEnterSequence,
  codexShortcutSequence,
  shouldCopyTerminalSelection,
  shouldPasteTerminalClipboard,
  shouldRestartExitedTerminal,
  shouldScrollTerminalPage,
  shouldSearchTerminalOutput,
  shouldSelectCodexDraft,
  shouldSendTerminalLineBreak
} from "./terminalShortcuts";
import { attachTerminalRedrawViewport, fitTerminalPreservingViewport } from "./terminalViewport";
import { attachTerminalOutput, createTerminalDeliveryGate } from "./terminalOutput";
import { terminalWriteScheduler } from "./terminalWriteScheduler";
import { surfaceIsLive, surfaceLifecycle, type SurfaceGate } from "../workspace/surfaceLifecycle";
import { boundsChanged, isGroupDragCapture } from "../workspace/canvasSelectionGesture";
import { createPinnedInputRefresh, limitPinnedTerminalInput, pinnedTerminalInput, type PinnedTerminalInput } from "./terminalPinnedInput";
import { terminalLinkTarget } from "./terminalLinkTarget";
import { terminalFileLinkProvider } from "./terminalFileLinks";
import { terminalQueryReplies } from "./terminalQueryReplies";
import { parseTerminalFileLink } from "../../../../shared/terminalFileLink";
import {
  constrainResize,
  snapMove,
  snapResize
} from "../workspace/snap";
import { shouldActivateCanvasFromClick } from "../workspace/focus";
import type { ResizeDirection } from "../workspace/snap";
import { terminalCanvasWidgetId } from "../workspace/canvasWidgetFocus";
import { compactPath, renameCommit, visibleTerminalTitle } from "./terminalTitle";
import { canvasCardPropsEqual } from "./terminalCardProps";
import { markBootOnce } from "../../lib/bootMarks";
import { webglContextPool } from "./webglContextPool";
import { skipEmptySelectionRedraws } from "./terminalSelectionRedraw";
const Canvas2DSkinView = lazy(() =>
  import("../skins/Canvas2DSkinView").then((m) => ({ default: m.Canvas2DSkinView }))
);
import { isPixelSkinThemeId, pixelSkinStateForSession } from "../skins/skinCatalog";
import { isPixelSkinPackId, usePixelSkinPackSummary } from "../skins/SkinAssets";
import { pixelSkinControlLayout, pixelSkinSurfaceBounds, skinDetailLevel } from "../skins/SkinLayout";

interface TerminalCardProps {
  terminalRuntime?: import("../../../../shared/contracts").CanvasTTYApi["terminal"];
  claudeCodeMcpEnabled?: boolean;
  grokAcpEnabled?: boolean;
  kimiAcpEnabled?: boolean;
  session: SessionSnapshot;
  shortcuts: ShortcutBindings;
  locale: LocaleId;
  palette: PaletteId;
  borderSkin: TerminalBorderSkinId;
  skinAnimationEnabled?: boolean;
  background: TerminalBackgroundId;
  backgroundsSuspended?: boolean;
  backgroundBrightness: number;
  backgroundContrast: number;
  backgroundSaturation: number;
  backgroundPaused: boolean;
  backgroundSpeed: number;
  backgroundScale: number;
  backgroundOffsetX: number;
  backgroundOffsetY: number;
  backgroundReadability: boolean;
  backgroundReadabilityStrength: number;
  backgroundPauseOnOutput: boolean;
  backgroundFocusDimming?: boolean;
  backgroundSynchronized: boolean;
  skinDetail: PixelSkinPreferredDetail;
  /** The canvas camera: drags read its zoom when they move; rendering subscribes to what it needs. */
  camera: CameraStore;
  stackIndex: number;
  snapEnabled: boolean;
  focusActivation: FocusActivation;
  invertTerminalWheel: boolean;
  copyOnSelect: boolean;
  terminalEngine?: TerminalEngineId;
  terminalPadding?: TerminalPadding;
  terminalPaddingPx?: number;
  onChangeTerminalPadding?(patch: { terminalPadding?: TerminalPadding; terminalPaddingPx?: number }): Promise<void> | void;
  captureCanvasWheelOverWidgets: boolean;
  focused: boolean;
  focusChangeSource: "explicit" | "hover";
  focusRevision: number;
  selected: boolean;
  forceMasterDetail: boolean;
  /** Multi-select group member: gets the selected outline without focus/WebGL side effects. */
  groupSelected?: boolean;
  /**
   * The card is CSS-hidden by an ancestor (HOME editing hides the whole window layer). One of the
   * inputs of the card's surface lifecycle (surfaceLifecycle.ts): a hidden card is suspended.
   */
  hidden?: boolean;
  renaming: boolean;
  fullscreen: boolean;
  /** The current layout's snap targets for this card; asked once when a drag or resize starts. */
  getSnapTargets(): readonly SessionBounds[];
  onToggleFullscreen(): void;
  onActivate(session: SessionSnapshot): void;
  onSelect(id: string): void;
  onRename(id: string, title: string): Promise<void>;
  onRenameEnd(): void;
  onBoundsChange(id: string, bounds: SessionBounds): void;
  onRestart(id: string, resume?: boolean): Promise<void>;
  /** `keepEnvironmentData` is the answer to "Keep environment data?" for a card in a plugin environment. */
  onDispose(id: string, keepEnvironmentData?: boolean): void;
  /** Saving sessions is on, so the per-card "Don't restore" choice applies. */
  restoreEnabled?: boolean;
  onOpenUrl(url: string): void;
}

interface DragState {
  pointerId: number;
  startClient: Point;
  startBounds: SessionBounds;
  /** Taken at the start: the other cards do not move while this one is dragged. */
  snapTargets: readonly SessionBounds[];
}

interface ResizeState extends DragState {
  direction: ResizeDirection;
}

const RESIZE_DIRECTIONS: ResizeDirection[] = ["n", "ne", "e", "se", "s", "sw", "w", "nw"];
const TERMINAL_FOCUS_IN = "\u001b[I";
const TERMINAL_FOCUS_OUT = "\u001b[O";
// The WebGL canvas backing store is layout x devicePixelRatio and xterm 6 has no
// DPR option, so above 1x its raster would be upscaled by the scene transform.
// Its cells are the DOM renderer's width snapped down to whole device pixels, so
// both renderer transitions refit the grid to fill the card with the active cells.
const WEBGL_MAX_SCALE = 1;

const SEARCH_DECORATIONS = {
  matchBackground: "#7b7899",
  matchBorder: "#7b7899",
  matchOverviewRuler: "#7b7899",
  activeMatchBackground: "#9a96c2",
  activeMatchBorder: "#9a96c2",
  activeMatchColorOverviewRuler: "#9a96c2"
} as const;

/**
 * A card renders again only when one of its props changes (snap targets by value): a pan re-renders the
 * workspace on every pointer move, and none of that reaches the cards.
 */
export const TerminalCard = memo(TerminalCardView, canvasCardPropsEqual);

function TerminalCardView({
  terminalRuntime = window.canvasTTY.terminal,
  session,
  claudeCodeMcpEnabled = false,
  grokAcpEnabled = false,
  kimiAcpEnabled = false,
  locale,
  palette,
  shortcuts,
  borderSkin: selectedBorderSkin,
  background,
  backgroundsSuspended = false,
  skinAnimationEnabled = true,
  backgroundBrightness,
  backgroundContrast,
  backgroundSaturation,
  backgroundPaused,
  backgroundSpeed,
  backgroundScale,
  backgroundOffsetX,
  backgroundOffsetY,
  backgroundReadability,
  backgroundReadabilityStrength,
  backgroundPauseOnOutput,
  backgroundFocusDimming,
  backgroundSynchronized,
  skinDetail,
  camera,
  stackIndex,
  snapEnabled,
  focusActivation,
  invertTerminalWheel,
  copyOnSelect,
  terminalEngine = "ghostty",
  terminalPadding = "comfortable",
  terminalPaddingPx = 16,
  onChangeTerminalPadding,
  captureCanvasWheelOverWidgets,
  focused,
  focusChangeSource,
  focusRevision,
  selected,
  forceMasterDetail,
  groupSelected,
  hidden = false,
  renaming,
  fullscreen,
  getSnapTargets,
  onToggleFullscreen,
  onActivate,
  onSelect,
  onRename,
  onRenameEnd,
  onBoundsChange,
  onRestart,
  onDispose,
  onOpenUrl,
  restoreEnabled = false
}: TerminalCardProps): React.JSX.Element {
  const borderSkin = terminalBorderSkinFallback(selectedBorderSkin);
  const customBorderSkin = isCustomTerminalBorderSkinId(selectedBorderSkin) ? selectedBorderSkin : undefined;
  const pixelSkinTheme = isPixelSkinThemeId(borderSkin) || isPixelSkinPackId(borderSkin) ? borderSkin : null;
  const pixelPack = usePixelSkinPackSummary(isPixelSkinPackId(borderSkin) ? borderSkin : null);
  const pixelArtState = pixelSkinStateForSession(session.status, session.turnCompleted);
  const card = useRef<HTMLElement>(null);
  const terminalHost = useRef<HTMLDivElement>(null);
  const backgroundOutputActivity = useRef<(() => void) | null>(null);
  const terminalRef = useRef<Terminal | null>(null);
  const ghosttySurfaceRef = useRef<GhosttyTerminalSurface | null>(null);
  const terminalWriterRef = useRef<((data: string) => void) | null>(null);
  const shortcutsRef = useRef(shortcuts);
  shortcutsRef.current = shortcuts;
  const nativeEditorRef = useRef(session.nativeEditor);
  nativeEditorRef.current = session.nativeEditor;
  const onOpenUrlRef = useRef(onOpenUrl);
  onOpenUrlRef.current = onOpenUrl;
  const renameInput = useRef<HTMLInputElement>(null);
  const renameInFlight = useRef(false);
  // Title the rename field was seeded with; the commit compares against this
  // snapshot so a shell title changing mid-edit cannot turn "no edit" into a rename.
  const renameInitial = useRef("");
  // Set once this rename session ended (commit or Escape) so a trailing blur
  // from the input unmounting cannot commit a second time.
  const renameClosed = useRef(false);
  const suppressFocusReport = useRef(false);
  const sessionExited = useRef(session.exitCode !== null);
  sessionExited.current = session.exitCode !== null;
  const sessionStartedAt = useRef(session.startedAt);
  sessionStartedAt.current = session.startedAt;
  const restartAction = useRef<(resume?: boolean) => Promise<void>>(async () => undefined);
  const invertTerminalWheelRef = useRef(invertTerminalWheel);
  invertTerminalWheelRef.current = invertTerminalWheel;
  const copyOnSelectRef = useRef(copyOnSelect);
  copyOnSelectRef.current = copyOnSelect;
  const captureCanvasWheelRef = useRef(captureCanvasWheelOverWidgets);
  captureCanvasWheelRef.current = captureCanvasWheelOverWidgets;
  const dragState = useRef<DragState | null>(null);
  const resizeState = useRef<ResizeState | null>(null);
  const deferredBounds = useRef<SessionBounds | null>(null);
  const remoteDrag = useDuoStore(duoWorkspace.subscribe, () => {
    const view = duoWorkspace.get();
    if (!view.connected) return undefined;
    const myRole = view.reply?.state.role;
    if (!myRole || myRole === "idle") return undefined;
    const active = view.reply?.snapshot?.drags?.find((entry) => entry.cardId === session.id);
    return active && active.author !== myRole ? active : undefined;
  });
  const remoteDragRef = useRef(remoteDrag);
  remoteDragRef.current = remoteDrag;
  const remoteDragMotion = useRef<{ x: number; y: number; tx: number; ty: number; frame: number; lastTime: number; active: boolean }>({
    x: session.position.x,
    y: session.position.y,
    tx: session.position.x,
    ty: session.position.y,
    frame: 0,
    lastTime: 0,
    active: false
  });
  const duoDragStream = useRef<{
    active: boolean;
    inFlight: boolean;
    lastSentAt: number;
    lastSentPos: { x: number; y: number } | null;
    latestPos: { x: number; y: number } | null;
    timer: ReturnType<typeof setTimeout> | null;
  }>({ active: false, inFlight: false, lastSentAt: 0, lastSentPos: null, latestPos: null, timer: null });
  const [position, setPosition] = useState(session.position);
  const [size, setSize] = useState(session.size);
  const [fullscreenSize, setFullscreenSize] = useState<Size | null>(null);
  const measureFullscreenSkin = fullscreen && pixelSkinTheme !== null;
  useLayoutEffect(() => {
    const element = card.current;
    if (!measureFullscreenSkin || !element) return;
    // The portal fills the viewport while the session retains its canvas bounds.
    const measure = (): void => {
      const width = element.clientWidth;
      const height = element.clientHeight;
      if (width > 0 && height > 0) {
        setFullscreenSize((current) => current?.width === width && current.height === height ? current : { width, height });
      }
    };
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(element);
    return () => observer.disconnect();
  }, [measureFullscreenSkin]);
  const skinSize = fullscreen && fullscreenSize ? fullscreenSize : size;
  const pixelDetail = pixelSkinTheme
    ? skinDetailLevel(skinDetail, forceMasterDetail || session.role === "orchestrator")
    : "minimal";
  const pixelSurfaceBounds = pixelSkinTheme
    ? pixelSkinSurfaceBounds(pixelSkinTheme, pixelDetail, skinSize.width, skinSize.height, 26,
      pixelPack?.apertures[pixelDetail] ?? pixelPack?.aperture)
    : null;
  const [restarting, setRestarting] = useState(false);
  const [optionsOpen, setOptionsOpen] = useState(false);
  const [noteDismissed, setNoteDismissed] = useState<string | null>(null);
  const [confirmClose, setConfirmClose] = useState(false);
  // Plugin badges and actions (EP-7); an action's answer shows as a toast on the card, as plain text.
  const pluginDecorations = usePluginCardDecorations(session);
  const [actionRunning, setActionRunning] = useState(false);
  const [actionToast, setActionToast] = useState<PluginCardActionResult | null>(null);
  const hasOptions = restoreEnabled || pluginDecorations.actions.length > 0 || Boolean(onChangeTerminalPadding);
  const runPluginAction = (action: PluginCardActionEntry): void => {
    setOptionsOpen(false);
    setActionRunning(true);
    void window.canvasTTY.plugins.invokeCardAction(action.pluginId, action.actionId, session.id)
      .then((result) => setActionToast({ tone: result.tone, message: result.message ?? `${action.title}: ${t(locale, "cardActionDone")}` }))
      .catch((error: unknown) => setActionToast({ tone: "error", message: error instanceof Error ? error.message : String(error) }))
      .finally(() => setActionRunning(false));
  };
  useEffect(() => {
    if (!actionToast) return;
    const timer = window.setTimeout(() => setActionToast(null), 20_000);
    return () => window.clearTimeout(timer);
  }, [actionToast]);
  const liveBounds = useRef<SessionBounds>({ position: session.position, size: session.size });
  // Continuous summary scaling is inherited from the scene without rendering every card.
  const summaryMode = useCameraSelector(camera, (current) => current.zoom < SUMMARY_ZOOM);
  const pixelControls = pixelSkinTheme
    ? pixelSkinControlLayout(pixelSkinTheme, pixelDetail, skinSize.width, skinSize.height, pixelPack?.controls?.[pixelDetail],
      2 + (summaryMode ? 0 : 1) + (session.exitCode !== null ? 1 : 0)
      + (session.exitCode !== null && session.provider !== "terminal" ? 1 : 0) + (hasOptions ? 1 : 0))
    : null;
  const webglScaleAllowed = useCameraSelector(camera, (current) => current.zoom <= WEBGL_MAX_SCALE);
  const hasAsciiBackground = background !== "none";
  const asciiBackgroundRef = useRef(hasAsciiBackground);
  asciiBackgroundRef.current = hasAsciiBackground;
  // The card keeps its fill when summary mode hides the transparent terminal surface.
  const terminalColors = terminalTheme(palette, pixelSkinTheme);
  const terminalBackground = terminalColors.background;
  const terminalForeground = terminalColors.foreground;
  const searchAddonRef = useRef<SearchAddon | null>(null);
  const webglAddonRef = useRef<WebglAddon | null>(null);
  const rendererCacheRef = useRef<ReturnType<typeof cacheTerminalRenderers>>(null);
  const fitRef = useRef<(() => void) | null>(null);
  const rendererTransitionRef = useRef<{
    snapshot: HTMLElement;
    screen: HTMLElement;
    opacity: string;
    frame: number | null;
    render: { dispose(): void } | null;
    fallback: number | null;
    visibilityCleanup: (() => void) | null;
  } | null>(null);
  const restoreRendererTransition = (): void => {
    const transition = rendererTransitionRef.current;
    if (!transition) return;
    rendererTransitionRef.current = null;
    if (transition.frame !== null) cancelAnimationFrame(transition.frame);
    if (transition.fallback !== null) window.clearTimeout(transition.fallback);
    transition.visibilityCleanup?.();
    transition.render?.dispose();
    transition.snapshot.remove();
    transition.screen.style.opacity = transition.opacity;
  };
  const beginRendererTransition = (terminal: Terminal): HTMLElement | null => {
    restoreRendererTransition();
    const element = terminal.element;
    const screen = element?.querySelector<HTMLElement>(".xterm-screen");
    if (!element || !screen || !screen.checkVisibility({ visibilityProperty: true })) return null;
    const webglCanvas = element.dataset.renderer === "webgl"
      ? screen.querySelector<HTMLCanvasElement>("canvas:not([class])") : null;
    if (webglCanvas?.getContext("webgl2")?.isContextLost()) return null;
    const snapshot = screen.cloneNode(true) as HTMLElement;
    snapshot.querySelectorAll("[data-renderer-parked]").forEach((element) => element.remove());
    // DOM renderer disposal removes its owner class; keep the cloned row styles scoped to the snapshot.
    for (const className of element.classList) {
      if (className.startsWith("xterm-dom-renderer-owner-") || className === "focus") snapshot.classList.add(className);
    }
    snapshot.setAttribute("data-renderer-transition", "true");
    snapshot.setAttribute("aria-hidden", "true");
    snapshot.inert = true;
    Object.assign(snapshot.style, {
      position: "absolute", left: `${screen.offsetLeft}px`, top: `${screen.offsetTop}px`,
      pointerEvents: "none", zIndex: "4", overflow: "hidden",
      backgroundColor: "var(--terminal-background, #202430)"
    });
    // cloneNode copies DOM rows, but canvas pixels must be copied before disposing WebGL.
    const canvases = snapshot.querySelectorAll("canvas");
    try {
      // Read back in the draw's task before Chromium discards the unpreserved buffer.
      if (webglCanvas && !drawTerminalWebglSnapshot(webglAddonRef.current, terminal.rows)) return null;
      screen.querySelectorAll<HTMLCanvasElement>("canvas:not([data-renderer-parked])").forEach((canvas, index) => {
        const context = canvases[index].getContext("2d");
        if (!context) throw new Error("Renderer snapshot unavailable");
        context.drawImage(canvas, 0, 0);
      });
    } catch {
      return null;
    }
    element.append(snapshot);
    const opacity = screen.style.opacity;
    // Keep xterm's input focused while hiding the replacement renderer behind the snapshot.
    screen.style.opacity = "0";
    const onVisibilityChange = (): void => {
      if (document.hidden) restoreRendererTransition();
    };
    document.addEventListener("visibilitychange", onVisibilityChange);
    rendererTransitionRef.current = {
      snapshot,
      screen,
      opacity,
      frame: null,
      render: null,
      fallback: window.setTimeout(restoreRendererTransition, 250),
      visibilityCleanup: () => document.removeEventListener("visibilitychange", onVisibilityChange)
    };
    return snapshot;
  };
  const revealRendererTransition = (terminal: Terminal, snapshot: HTMLElement): void => {
    const transition = rendererTransitionRef.current;
    if (!transition || transition.snapshot !== snapshot) return;
    const removeAfterPaint = (): void => {
      if (rendererTransitionRef.current !== transition) return;
      transition.frame = null;
      // Different renderer cell grids must never be blended into double text.
      restoreRendererTransition();
    };
    const ready = (): void => {
      if (rendererTransitionRef.current !== transition || transition.frame !== null) return;
      transition.render?.dispose();
      transition.render = null;
      transition.frame = requestAnimationFrame(() => {
        transition.frame = requestAnimationFrame(removeAfterPaint);
      });
    };
    transition.render = terminal.onRender(ready);
    terminal.refresh(0, terminal.rows - 1);
  };
  const lifecycle = surfaceLifecycle({ summary: summaryMode, hidden, focused });
  const lifecycleRef = useRef(lifecycle);
  lifecycleRef.current = lifecycle;
  const pinnedInputRefreshRef = useRef<(() => void) | null>(null);
  const searchInputRef = useRef<HTMLInputElement>(null);
  const searchOpenRef = useRef(false);
  const [searchOpen, setSearchOpen] = useState(false);
  const [searchQuery, setSearchQuery] = useState("");
  const [searchMatches, setSearchMatches] = useState<{ current: number; total: number }>({ current: 0, total: 0 });
  // Last OSC 0/2 title the shell reported; display-only, never persisted.
  const [oscTitle, setOscTitle] = useState<string | null>(null);
  const titleSource = { title: session.title, titleCustomized: session.titleCustomized, oscTitle };
  const visibleTitle = visibleTerminalTitle({ ...titleSource, cwdLabel: compactPath(session.cwd) });
  // Same precedence, but the tooltip shows the full path when the cwd is the label.
  const visibleTitleTooltip = visibleTerminalTitle({ ...titleSource, cwdLabel: session.cwd });
  const visibleTitleRef = useRef(visibleTitle);
  visibleTitleRef.current = visibleTitle;

  restartAction.current = async (resume = false) => {
    if (restarting || !sessionExited.current) return;
    setRestarting(true);
    try {
      await onRestart(session.id, resume);
      const ghostty = ghosttySurfaceRef.current;
      if (ghostty) terminalRuntime.resize(session.id, ghostty.cols, ghostty.rows);
      const terminal = terminalRef.current;
      if (terminal) terminalRuntime.resize(session.id, terminal.cols, terminal.rows);
    } finally {
      setRestarting(false);
    }
  };

  useEffect(() => {
    const bounds = { position: session.position, size: session.size };
    if (dragState.current || resizeState.current || remoteDragRef.current) {
      if (dragState.current || resizeState.current) deferredBounds.current = bounds;
      return;
    }
    deferredBounds.current = null;
    liveBounds.current = bounds;
    setPosition(bounds.position);
    setSize(bounds.size);
  }, [session.position, session.size]);

  useEffect(() => {
    const motion = remoteDragMotion.current;
    if (!remoteDrag || dragState.current || resizeState.current) {
      if (motion.frame) {
        cancelAnimationFrame(motion.frame);
        motion.frame = 0;
      }
      if (motion.active) {
        motion.active = false;
        const settled = { x: motion.tx, y: motion.ty };
        liveBounds.current = { position: settled, size: liveBounds.current.size };
        setPosition(settled);
      }
      return;
    }
    if (!motion.active) {
      motion.x = liveBounds.current.position.x;
      motion.y = liveBounds.current.position.y;
      motion.active = true;
      motion.lastTime = performance.now();
    }
    motion.tx = remoteDrag.x;
    motion.ty = remoteDrag.y;
    if (Math.hypot(motion.tx - motion.x, motion.ty - motion.y) > 1600) {
      motion.x = motion.tx;
      motion.y = motion.ty;
    }
    const tick = (now: number): void => {
      motion.frame = 0;
      if (!motion.active) return;
      const dt = Math.min(64, Math.max(1, now - motion.lastTime));
      motion.lastTime = now;
      const alpha = 1 - Math.exp(-dt / 60);
      const dx = motion.tx - motion.x;
      const dy = motion.ty - motion.y;
      if (Math.hypot(dx, dy) < 0.35) {
        motion.x = motion.tx;
        motion.y = motion.ty;
      } else {
        motion.x += dx * alpha;
        motion.y += dy * alpha;
        motion.frame = requestAnimationFrame(tick);
      }
      const el = card.current;
      if (el && !fullscreen) {
        el.style.transform = `translate3d(${motion.x}px, ${motion.y}px, 0)`;
      }
    };
    if (!motion.frame) {
      motion.lastTime = performance.now();
      motion.frame = requestAnimationFrame(tick);
    }
  }, [remoteDrag, fullscreen]);

  useEffect(() => {
    return () => {
      const motion = remoteDragMotion.current;
      if (motion.frame) cancelAnimationFrame(motion.frame);
      const stream = duoDragStream.current;
      if (stream.timer) clearTimeout(stream.timer);
      if (stream.active) {
        stream.active = false;
        const view = duoWorkspace.get();
        if (view.connected && view.reply?.state.role && view.reply.state.role !== "idle") {
          void duoWorkspace.command({ action: "drag", cardId: session.id, active: false }).catch(() => undefined);
        }
      }
    };
  }, [session.id]);

  useEffect(() => {
    const host = terminalHost.current;
    if (!host) return;

    const openFile = (event: MouseEvent, reference: string): void => {
      event.preventDefault();
      event.stopPropagation();
      void terminalRuntime.openFile(session.id, reference).catch((error: unknown) => {
        setActionToast({ tone: "error", message: error instanceof Error ? error.message : String(error) });
      });
    };

    const resolveMonoFont = (): string =>
      getComputedStyle(document.documentElement).getPropertyValue("--font-mono").trim()
      || '"JetBrains Mono", "Cascadia Code", monospace';

    if (terminalEngine === "ghostty") {
      setOscTitle(null);
      let lastReportedGrid = "";
      const reportGrid = (cols: number, rows: number): void => {
        const grid = `${cols}x${rows}`;
        if (grid === lastReportedGrid) return;
        lastReportedGrid = grid;
        terminalRuntime.resize(session.id, cols, rows);
      };

      const pinnedInput = document.createElement("div");
      pinnedInput.className = "terminal-card__pinned-input";
      pinnedInput.hidden = true;
      pinnedInput.setAttribute("aria-hidden", "true");
      host.append(pinnedInput);

      let pinnedRows = 0;
      let onScreen = true;
      let pinnedLayoutChanged = true;
      let maxPinnedRows = 1;
      let renderedPinnedInput: (PinnedTerminalInput & { cols: number }) | null = null;
      let ghosttySurface: GhosttyTerminalSurface | null = null;

      const renderPinnedInput = (): void => {
        const surface = ghosttySurface;
        // Skip transient DEC 2026 / CSI 3 J redraw frames; pinnedInput is a pure bottom overlay
        // on Ghostty and never resizes the PTY grid or triggers SIGWINCH.
        if (!surface || surface.isRedrawing) return;
        const completePinned = pinnedTerminalInput(surface.getBufferLike(), surface.rows);
        const previous = renderedPinnedInput;
        if (!completePinned && previous === null) return;
        const layoutChanged = pinnedLayoutChanged || previous === null;
        if (completePinned && layoutChanged) maxPinnedRows = Math.max(1, Math.floor(host.clientHeight / (14 * 1.2) / 2));
        const pinned = completePinned ? limitPinnedTerminalInput(completePinned, maxPinnedRows) : null;
        const nextRows = pinned?.rows.length ?? 0;
        const changed = pinned && (!previous || previous.cols !== surface.cols
          || previous.cursorRow !== pinned.cursorRow || previous.cursorColumn !== pinned.cursorColumn
          || previous.rows.length !== pinned.rows.length
          || pinned.rows.some((text, index) => text !== previous.rows[index]));
        if (pinned && !changed && !layoutChanged) return;
        const width = pinned && layoutChanged ? host.clientWidth : 0;
        pinnedLayoutChanged = false;
        if ((pinned !== null) !== (previous !== null)) {
          pinnedInput.hidden = pinned === null;
          host.classList.toggle("terminal-card__surface--pinned-input", pinned !== null);
        }
        if (pinned) {
          if (nextRows !== pinnedRows) {
            host.style.setProperty("--pinned-input-height", `calc(${nextRows} * 1.2em)`);
            pinnedInput.style.setProperty("--pinned-row-count", String(nextRows));
          }
          if (layoutChanged) {
            pinnedInput.style.left = "0px";
            pinnedInput.style.width = `${width}px`;
          }
          if (previous?.cols !== surface.cols) pinnedInput.style.setProperty("--pinned-terminal-columns", String(surface.cols));
          if (changed) {
            pinnedInput.replaceChildren(...pinned.rows.map((text, rowIndex) => {
              const row = document.createElement("div");
              row.className = "terminal-card__pinned-input-row";
              for (const part of text.match(/\s+|\S+/gu) ?? []) {
                if (/^\s+$/u.test(part)) row.append(document.createTextNode(part));
                else {
                  const word = document.createElement("span");
                  word.textContent = part;
                  row.append(word);
                }
              }
              if (rowIndex === pinned.cursorRow) {
                const cursorColumn = Math.min(pinned.cursorColumn, Math.max(0, surface.cols - 1));
                row.classList.add("terminal-card__pinned-input-row--cursor");
                row.dataset.cursorColumn = String(cursorColumn);
                row.style.setProperty("--pinned-cursor-column", String(cursorColumn));
              }
              return row;
            }));
            renderedPinnedInput = { ...pinned, cols: surface.cols };
          }
        } else {
          host.style.removeProperty("--pinned-input-height");
          if (renderedPinnedInput !== null) {
            pinnedInput.replaceChildren();
            renderedPinnedInput = null;
          }
          pinnedInput.style.removeProperty("--pinned-terminal-columns");
          pinnedInput.style.removeProperty("--pinned-row-count");
        }
        pinnedRows = nextRows;
      };

      const pinnedRefresh = createPinnedInputRefresh({
        isLive: () => surfaceIsLive(lifecycleRef.current) && onScreen && !document.hidden,
        refresh: renderPinnedInput,
        requestFrame: (callback) => requestAnimationFrame(callback),
        cancelFrame: (frame) => cancelAnimationFrame(frame)
      });
      const updatePinnedInput = pinnedRefresh.schedule;
      const invalidatePinnedLayout = (): void => {
        pinnedLayoutChanged = true;
        updatePinnedInput();
      };
      const pinnedVisibility = new IntersectionObserver(([entry]) => {
        onScreen = entry.isIntersecting;
        if (onScreen) invalidatePinnedLayout();
      });
      pinnedVisibility.observe(host);
      document.addEventListener("visibilitychange", invalidatePinnedLayout);
      pinnedInputRefreshRef.current = invalidatePinnedLayout;

      ghosttySurface = new GhosttyTerminalSurface({
        host,
        initialCols: INITIAL_TERMINAL_COLS,
        initialRows: INITIAL_TERMINAL_ROWS,
        fontFamily: resolveMonoFont(),
        fontSize: 14,
        lineHeight: 1.2,
        scrollbackLines: 5_000,
        theme: terminalTheme(palette, pixelSkinTheme, hasAsciiBackground),
        asciiReadable: hasAsciiBackground && backgroundReadability,
        readabilityStrength: backgroundReadabilityStrength / 100,
        isMacOS: window.canvasTTY.window.isMacOS,
        getCopyOnSelect: () => copyOnSelectRef.current,
        getInvertWheel: () => invertTerminalWheelRef.current,
        getCaptureCanvasWheel: () => captureCanvasWheelRef.current,
        getSuppressFocusReport: () => suppressFocusReport.current,
        onData: (data, isReply = false) => {
          if (suppressFocusReport.current && (data === TERMINAL_FOCUS_IN || data === TERMINAL_FOCUS_OUT)) return;
          const text = data.startsWith("\u001b[200~")
            ? data.slice(6).replace(/\u001b\[201~$/, "") : data;
          if (!isReply && !text.startsWith("\u001b") && /[^\u0000-\u001f\u007f]/.test(text)) {
            window.dispatchEvent(new CustomEvent("canvastty:terminal-input", { detail: { sessionId: session.id } }));
          }
          terminalRuntime.input(session.id, data, isReply);
        },
        onResize: (cols, rows) => {
          reportGrid(cols, rows);
          invalidatePinnedLayout();
        },
        onTitleChange: (title) => setOscTitle(title),
        onOpenUrl: (uri) => onOpenUrlRef.current(uri),
        onOpenFile: openFile,
        canOpenFile: (reference) => terminalRuntime.canOpenFile(session.id, reference),
        onSearchResults: (results) => setSearchMatches(results),
        onViewportOrCursorChange: updatePinnedInput,
        customKeyEventHandler: (event) => {
          const surface = ghosttySurface;
          if (!surface || event.isComposing) return true;
          const editor = nativeEditorRef.current;
          const editorAction = editor && (
            [editor.submit, editor.submitAlternate, editor.submitSuper].some((binding) => matchesShortcut(event, binding)) ? "submit"
              : matchesShortcut(event, editor.newline) ? "newline"
                : matchesShortcut(event, editor.selectAll) ? "selectAll" : null
          );
          if (editor && editorAction && event.type === "keydown" && !event.isComposing) {
            const sequence = (editorAction === "submit" ? editor.submitSequence
              : editorAction === "newline" ? editor.newlineSequence : undefined) ?? codexShortcutSequence(event);
            if (sequence !== null) {
              event.preventDefault();
              event.stopPropagation();
              if (matchesShortcut(event, editor.selectAll)) surface.clearSelection();
              terminalRuntime.input(session.id, sequence);
              return false;
            }
          }
          const selectCodexDraft = nativeEditorRef.current?.selectAll ? false
            : shouldSelectCodexDraft(event, window.canvasTTY.window.isMacOS, session.provider);
          if (selectCodexDraft) {
            event.preventDefault();
            event.stopPropagation();
            surface.clearSelection();
            terminalRuntime.input(session.id, CODEX_SELECT_ALL_SEQUENCE);
            return false;
          }
          if (matchesShortcut(event, shortcutsRef.current.toggleDetail)
            && terminalHost.current?.closest(".terminal-card")?.getAttribute("data-pixel-skin") === "true") {
            return false;
          }
          if (shouldSearchTerminalOutput(event, shortcutsRef.current)) {
            event.preventDefault();
            event.stopPropagation();
            if (searchOpenRef.current) {
              searchInputRef.current?.focus();
              searchInputRef.current?.select();
            } else {
              setSearchOpen(true);
            }
            return false;
          }
          if (shouldRestartExitedTerminal(event, sessionExited.current, shortcutsRef.current)) {
            event.preventDefault();
            event.stopPropagation();
            void restartAction.current();
            return false;
          }
          if (!nativeEditorRef.current && shouldSendTerminalLineBreak(event)) {
            event.preventDefault();
            event.stopPropagation();
            terminalRuntime.input(session.id, SHIFT_ENTER_SEQUENCE);
            return false;
          }
          const pageDirection = shouldScrollTerminalPage(event, shortcutsRef.current);
          if (pageDirection !== 0 && surface.getBufferLike().type === "normal") {
            event.preventDefault();
            event.stopPropagation();
            surface.scrollPages(pageDirection);
            return false;
          }
          if (shouldCopyTerminalSelection(event, surface.hasSelection() || session.provider === "codex", shortcutsRef.current)) {
            event.preventDefault();
            event.stopPropagation();
            if (surface.hasSelection()) window.canvasTTY.clipboard.writeText(surface.getSelection());
            else if (session.provider === "codex") terminalRuntime.input(session.id,
              event.ctrlKey && !event.shiftKey && !event.altKey && !event.metaKey && event.code === "KeyC"
                ? "\u0003" : "\u001b[99;9u");
            return false;
          }
          const windowsCodexImagePaste = window.canvasTTY.window.platform === "win32"
            && session.provider === "codex" && event.type === "keydown" && !event.isComposing
            && matchesShortcut(event, "Ctrl+V");
          const clipboardPaste = shouldPasteTerminalClipboard(event, shortcutsRef.current);
          if (!clipboardPaste && !windowsCodexImagePaste) {
            const codexEnter = codexEnterSequence(event, session.provider);
            if (codexEnter !== null) {
              event.preventDefault();
              event.stopPropagation();
              terminalRuntime.input(session.id, codexEnter);
              return false;
            }
            return true;
          }

          event.preventDefault();
          event.stopPropagation();
          const pasteStartedAt = sessionStartedAt.current;
          const acceptsPaste = () => ghosttySurfaceRef.current === surface && !sessionExited.current
            && sessionStartedAt.current === pasteStartedAt;
          if (!acceptsPaste()) return false;
          void window.canvasTTY.clipboard.hasImage()
            .then(async (hasImage) => {
              if (!acceptsPaste()) return;
              if (hasImage) {
                terminalRuntime.input(session.id, "\u0016");
                return;
              }
              if (!clipboardPaste) {
                terminalRuntime.input(session.id, "\u0016");
                return;
              }
              const text = await window.canvasTTY.clipboard.readText();
              if (text && acceptsPaste()) surface.paste(text);
            })
            .catch(() => setActionToast({ tone: "error", message: t(locale, "clipboardReadFailed") }));
          return false;
        },
      });

      ghosttySurfaceRef.current = ghosttySurface;
      ghosttySurface.setLive(surfaceIsLive(lifecycleRef.current));
      fitRef.current = () => ghosttySurface?.fit();

      const outputWriter = terminalWriteScheduler().create(
        (data, parsed) => ghosttySurface?.write(data, parsed),
        (error) => {
          console.error("CanvasTTY could not parse terminal output.", error);
          setActionToast({ tone: "error", message: error instanceof Error ? error.message : String(error) });
        },
        // libghostty-vt WASM parses tens of MB/s; keep full TUI DEC 2026 frames intact instead of slicing at 8 KB.
        { chunkSize: 262_144 }
      );
      terminalWriterRef.current = outputWriter.write;

      const unsubscribe = attachTerminalOutput(
        terminalRuntime,
        session.id,
        (data, parsed) => {
          backgroundOutputActivity.current?.();
          outputWriter.write(data, parsed);
        },
        (error) => {
          console.error("CanvasTTY could not load terminal history.", error);
          outputWriter.write(`\r\n[CanvasTTY] ${t(locale, "terminalHistoryFailed")}\r\n`);
        },
        (missing) => t(locale, "terminalReplayTrimmed").replace("{count}", String(missing))
      );

      markBootOnce("restoredTerminalInteractive");
      const fontsReady = document.fonts?.ready.then(() => {
        if (ghosttySurfaceRef.current === ghosttySurface) ghosttySurface?.refreshMetrics();
      });
      void fontsReady;

      return () => {
        fitRef.current = null;
        unsubscribe();
        if (terminalWriterRef.current === outputWriter.write) terminalWriterRef.current = null;
        outputWriter.dispose();
        pinnedVisibility.disconnect();
        document.removeEventListener("visibilitychange", invalidatePinnedLayout);
        pinnedRefresh.dispose();
        if (pinnedInputRefreshRef.current === invalidatePinnedLayout) pinnedInputRefreshRef.current = null;
        host.classList.remove("terminal-card__surface--pinned-input");
        host.style.removeProperty("--pinned-input-height");
        pinnedInput.remove();
        renderedPinnedInput = null;
        if (ghosttySurfaceRef.current === ghosttySurface) ghosttySurfaceRef.current = null;
        ghosttySurface?.dispose();
      };
    }

    const terminal = new Terminal({
      cols: INITIAL_TERMINAL_COLS,
      rows: INITIAL_TERMINAL_ROWS,
      cursorBlink: true,
      cursorStyle: "block",
      fontFamily: resolveMonoFont(),
      fontSize: 14,
      lineHeight: 1.2,
      scrollback: 5_000,
      // Keep the reader's scrollback position while their live input is echoed
      // into the pinned row below it.
      scrollOnUserInput: false,
      allowTransparency: true,
      // Readability uses a backdrop; contrast correction can turn ANSI menu text black.
      minimumContrastRatio: 1,
      macOptionClickForcesSelection: copyOnSelectRef.current,
      altClickMovesCursor: !(copyOnSelectRef.current && window.canvasTTY.window.isMacOS),
      // Search decorations (highlighting every match and reporting the match
      // count) are proposed API in xterm; without this flag findNext throws and
      // the counter never leaves 0/0. The flag only unlocks that surface.
      allowProposedApi: true,
      theme: terminalTheme(palette, pixelSkinTheme, hasAsciiBackground),
      // OSC 8 hyperlinks are handled by xterm itself rather than WebLinksAddon.
      // Without an explicit handler, xterm shows its own confirm() prompt and
      // attempts window.open(), bypassing CanvasTTY's link destination chooser.
      linkHandler: {
        allowNonHttpProtocols: true,
        activate: (event, uri, range) => {
          if (parseTerminalFileLink(uri)) {
            openFile(event, uri);
            return;
          }
          event.preventDefault();
          event.stopPropagation();
          onOpenUrlRef.current(terminalLinkTarget(uri, range, terminal.buffer.active, terminal.cols));
        }
      }
    });
    const fitAddon = new FitAddon();
    const searchAddon = new SearchAddon();
    const webLinksAddon = new WebLinksAddon((event, uri) => {
      event.preventDefault();
      event.stopPropagation();
      onOpenUrlRef.current(uri);
    });
    terminal.loadAddon(fitAddon);
    terminal.loadAddon(searchAddon);
    searchAddonRef.current = searchAddon;
    terminal.loadAddon(webLinksAddon);
    const fileLinks = terminal.registerLinkProvider(terminalFileLinkProvider(
      terminal, openFile, (reference) => terminalRuntime.canOpenFile(session.id, reference)
    ));
    terminal.open(host);
    const rendererCache = cacheTerminalRenderers(terminal);
    rendererCacheRef.current = rendererCache;
    const screen = terminal.element?.querySelector<HTMLElement>(".xterm-screen");
    const pinnedInput = document.createElement("div");
    pinnedInput.className = "terminal-card__pinned-input";
    pinnedInput.hidden = true;
    pinnedInput.setAttribute("aria-hidden", "true");
    host.append(pinnedInput);
    let pinnedRows = 0;
    let redrawViewportPending = false;
    let pinnedFitFrame: number | null = null;
    let onScreen = false;
    let pinnedLayoutChanged = true;
    let maxPinnedRows = 1;
    let renderedPinnedInput: (PinnedTerminalInput & { cols: number }) | null = null;
    const renderPinnedInput = (): void => {
      if (terminal.modes?.synchronizedOutputMode || redrawViewportPending) return;
      // Include reserved rows so showing the pinned input cannot sustain its own visibility.
      const completePinned = pinnedTerminalInput(terminal.buffer.active, terminal.rows + pinnedRows);
      const previous = renderedPinnedInput;
      if (!completePinned && previous === null) return;
      const layoutChanged = pinnedLayoutChanged || previous === null;
      if (completePinned && layoutChanged) maxPinnedRows = Math.max(1, Math.floor(host.clientHeight / (14 * 1.2) / 2));
      const pinned = completePinned ? limitPinnedTerminalInput(completePinned, maxPinnedRows) : null;
      const nextRows = pinned?.rows.length ?? 0;
      const changed = pinned && (!previous || previous.cols !== terminal.cols
        || previous.cursorRow !== pinned.cursorRow || previous.cursorColumn !== pinned.cursorColumn
        || previous.rows.length !== pinned.rows.length
        || pinned.rows.some((text, index) => text !== previous.rows[index]));
      if (pinned && !changed && !layoutChanged) return;
      // Finish geometry reads before mutating classes, styles or rows.
      const left = pinned && layoutChanged ? screen?.offsetLeft ?? 0 : 0;
      const width = pinned && layoutChanged ? screen?.clientWidth ?? host.clientWidth : 0;
      pinnedLayoutChanged = false;
      if ((pinned !== null) !== (previous !== null)) {
        pinnedInput.hidden = pinned === null;
        host.classList.toggle("terminal-card__surface--pinned-input", pinned !== null);
      }
      if (pinned) {
        if (nextRows !== pinnedRows) {
          host.style.setProperty("--pinned-input-height", `calc(${nextRows} * 1.2em)`);
          pinnedInput.style.setProperty("--pinned-row-count", String(nextRows));
        }
        if (layoutChanged) {
          pinnedInput.style.left = `${left}px`;
          pinnedInput.style.width = `${width}px`;
        }
        if (previous?.cols !== terminal.cols) pinnedInput.style.setProperty("--pinned-terminal-columns", String(terminal.cols));
        if (changed) {
          pinnedInput.replaceChildren(...pinned.rows.map((text, rowIndex) => {
            const row = document.createElement("div");
            row.className = "terminal-card__pinned-input-row";
            for (const part of text.match(/\s+|\S+/gu) ?? []) {
              if (/^\s+$/u.test(part)) {
                row.append(document.createTextNode(part));
              } else {
                const word = document.createElement("span");
                word.textContent = part;
                row.append(word);
              }
            }
            if (rowIndex === pinned.cursorRow) {
              const cursorColumn = Math.min(pinned.cursorColumn, Math.max(0, terminal.cols - 1));
              row.classList.add("terminal-card__pinned-input-row--cursor");
              row.dataset.cursorColumn = String(cursorColumn);
              row.style.setProperty("--pinned-cursor-column", String(cursorColumn));
            }
            return row;
          }));
          renderedPinnedInput = { ...pinned, cols: terminal.cols };
        }
      } else {
        host.style.removeProperty("--pinned-input-height");
        if (renderedPinnedInput !== null) {
          pinnedInput.replaceChildren();
          renderedPinnedInput = null;
        }
        pinnedInput.style.removeProperty("--pinned-terminal-columns");
        pinnedInput.style.removeProperty("--pinned-row-count");
      }
      if (nextRows !== pinnedRows) {
        pinnedRows = nextRows;
        if (pinnedFitFrame === null) pinnedFitFrame = requestAnimationFrame(() => {
          pinnedFitFrame = null;
          if (surfaceIsLive(lifecycleRef.current)) fitRef.current?.();
        });
      }
    };
    const pinnedRefresh = createPinnedInputRefresh({
      isLive: () => surfaceIsLive(lifecycleRef.current) && onScreen && !document.hidden,
      refresh: renderPinnedInput,
      requestFrame: (callback) => requestAnimationFrame(callback),
      cancelFrame: (frame) => cancelAnimationFrame(frame)
    });
    let redrawPendingTimer: number | null = null;
    const updatePinnedInput = pinnedRefresh.schedule;
    const invalidatePinnedLayout = (): void => {
      pinnedLayoutChanged = true;
      updatePinnedInput();
    };
    const pinnedVisibility = new IntersectionObserver(([entry]) => {
      onScreen = entry.isIntersecting;
      if (onScreen) invalidatePinnedLayout();
    });
    pinnedVisibility.observe(host);
    document.addEventListener("visibilitychange", invalidatePinnedLayout);
    pinnedInputRefreshRef.current = invalidatePinnedLayout;
    const pinnedScroll = terminal.onScroll(updatePinnedInput);
    const pinnedCursor = terminal.onCursorMove(updatePinnedInput);
    const pinnedOutput = terminal.onWriteParsed(updatePinnedInput);
    setOscTitle(null);
    const detachRedrawViewport = attachTerminalRedrawViewport(terminal, (pending) => {
      redrawViewportPending = pending;
      if (redrawPendingTimer !== null) {
        window.clearTimeout(redrawPendingTimer);
        redrawPendingTimer = null;
      }
      if (pending) {
        redrawPendingTimer = window.setTimeout(() => {
          redrawPendingTimer = null;
          if (redrawViewportPending && !terminal.modes.synchronizedOutputMode) {
            redrawViewportPending = false;
            updatePinnedInput();
          }
        }, 250);
      } else {
        updatePinnedInput();
      }
    });
    const restoreSelectionRedraws = skipEmptySelectionRedraws(terminal);
    let lastReportedGrid = "";
    const reportGrid = (cols: number, rows: number): void => {
      const grid = `${cols}x${rows}`;
      if (grid === lastReportedGrid) return;
      lastReportedGrid = grid;
      terminalRuntime.resize(session.id, cols, rows);
    };
    const resize = terminal.onResize(({ cols, rows }) => {
      reportGrid(cols, rows);
      invalidatePinnedLayout();
    });
    const pool = webglContextPool();
    const outputWriter = terminalWriteScheduler().create((data, parsed) => terminal.write(data, parsed), (error) => {
      console.error("CanvasTTY could not parse terminal output.", error);
      setActionToast({ tone: "error", message: error instanceof Error ? error.message : String(error) });
    });
    terminalWriterRef.current = outputWriter.write;
    const unsubscribe = attachTerminalOutput(
      terminalRuntime,
      session.id,
      (data, parsed) => {
        pool.touch(session.id);
        backgroundOutputActivity.current?.();
        outputWriter.write(data, parsed);
      },
      (error) => {
        console.error("CanvasTTY could not load terminal history.", error);
        outputWriter.write(`\r\n[CanvasTTY] ${t(locale, "terminalHistoryFailed")}\r\n`);
      },
      // Same locale capture as the notice above: this effect is scoped to the session.
      (missing) => t(locale, "terminalReplayTrimmed").replace("{count}", String(missing))
    );
    const fit = (): void => {
      try {
        const dimensions = fitAddon.proposeDimensions();
        if (!dimensions || !Number.isFinite(dimensions.cols) || !Number.isFinite(dimensions.rows)) return;
        fitTerminalPreservingViewport(terminal, () => fitAddon.fit());
        reportGrid(terminal.cols, terminal.rows);
        invalidatePinnedLayout();
      } catch {
        // A hidden semantic-zoom surface has no measurable rows yet.
      }
    };
    fitRef.current = fit;
    terminal.attachCustomKeyEventHandler((event) => {
      if (event.isComposing) return true;
      const editor = nativeEditorRef.current;
      const editorAction = editor && (
        [editor.submit, editor.submitAlternate, editor.submitSuper].some((binding) => matchesShortcut(event, binding)) ? "submit"
          : matchesShortcut(event, editor.newline) ? "newline"
            : matchesShortcut(event, editor.selectAll) ? "selectAll" : null
      );
      if (editor && editorAction && event.type === "keydown" && !event.isComposing) {
        const sequence = (editorAction === "submit" ? editor.submitSequence
          : editorAction === "newline" ? editor.newlineSequence : undefined) ?? codexShortcutSequence(event);
        if (sequence !== null) {
          event.preventDefault();
          event.stopPropagation();
          if (matchesShortcut(event, editor.selectAll)) terminal.clearSelection();
          terminalRuntime.input(session.id, sequence);
          return false;
        }
      }
      const selectCodexDraft = nativeEditorRef.current?.selectAll ? false
        : shouldSelectCodexDraft(event, window.canvasTTY.window.isMacOS, session.provider);
      if (selectCodexDraft) {
        event.preventDefault();
        event.stopPropagation();
        terminal.clearSelection();
        terminalRuntime.input(session.id, CODEX_SELECT_ALL_SEQUENCE);
        return false;
      }
      if (matchesShortcut(event, shortcutsRef.current.toggleDetail)
        && terminalHost.current?.closest(".terminal-card")?.getAttribute("data-pixel-skin") === "true") {
        return false;
      }
      if (shouldSearchTerminalOutput(event, shortcutsRef.current)) {
        // The configured search shortcut belongs to scrollback, never the shell.
        event.preventDefault();
        event.stopPropagation();
        if (searchOpenRef.current) {
          searchInputRef.current?.focus();
          searchInputRef.current?.select();
        } else {
          setSearchOpen(true);
        }
        return false;
      }
      if (shouldRestartExitedTerminal(event, sessionExited.current, shortcutsRef.current)) {
        event.preventDefault();
        event.stopPropagation();
        void restartAction.current();
        return false;
      }
      if (!nativeEditorRef.current && shouldSendTerminalLineBreak(event)) {
        event.preventDefault();
        event.stopPropagation();
        terminalRuntime.input(session.id, SHIFT_ENTER_SEQUENCE);
        return false;
      }
      const pageDirection = shouldScrollTerminalPage(event, shortcutsRef.current);
      if (pageDirection !== 0 && terminal.buffer.active.type === "normal") {
        // In the normal buffer PgUp/PgDn page the scrollback; in the alternate
        // buffer they fall through to the application (vim, less, agent TUI).
        event.preventDefault();
        event.stopPropagation();
        terminal.scrollPages(pageDirection);
        return false;
      }
      if (shouldCopyTerminalSelection(event, terminal.hasSelection() || session.provider === "codex", shortcutsRef.current)) {
        event.preventDefault();
        event.stopPropagation();
        if (terminal.hasSelection()) window.canvasTTY.clipboard.writeText(terminal.getSelection());
        else if (session.provider === "codex") terminalRuntime.input(session.id,
          event.ctrlKey && !event.shiftKey && !event.altKey && !event.metaKey && event.code === "KeyC"
            ? "\u0003" : "\u001b[99;9u");
        return false;
      }
      // Codex's native image shortcut must survive Windows paste bindings and
      // xterm's extended-key encoding. Other CLIs retain their literal Ctrl+V.
      const windowsCodexImagePaste = window.canvasTTY.window.platform === "win32"
        && session.provider === "codex" && event.type === "keydown" && !event.isComposing
        && matchesShortcut(event, "Ctrl+V");
      const clipboardPaste = shouldPasteTerminalClipboard(event, shortcutsRef.current);
      if (!clipboardPaste && !windowsCodexImagePaste) {
        const codexEnter = codexEnterSequence(event, session.provider);
        if (codexEnter !== null) {
          event.preventDefault();
          event.stopPropagation();
          terminalRuntime.input(session.id, codexEnter);
          return false;
        }
        return true;
      }

      event.preventDefault();
      event.stopPropagation();
      const pasteStartedAt = sessionStartedAt.current;
      const acceptsPaste = () => terminalRef.current === terminal && !sessionExited.current
        && sessionStartedAt.current === pasteStartedAt;
      if (!acceptsPaste()) return false;
      void window.canvasTTY.clipboard.hasImage()
        .then(async (hasImage) => {
          if (!acceptsPaste()) return;
          if (hasImage) {
            terminalRuntime.input(session.id, "\u0016");
            return;
          }
          if (!clipboardPaste) {
            // Without an image, preserve the CLI's literal Ctrl+V semantics.
            terminalRuntime.input(session.id, "\u0016");
            return;
          }
          const text = await window.canvasTTY.clipboard.readText();
          if (text && acceptsPaste()) terminal.paste(text);
        })
        .catch(() => setActionToast({ tone: "error", message: t(locale, "clipboardReadFailed") }));
      return false;
    });
    const detachMouseCoordinateAdapter = screen
      ? attachTerminalMouseCoordinateAdapter(
        screen,
        () => invertTerminalWheelRef.current ? -1 : 1,
        () => captureCanvasWheelRef.current,
        () => copyOnSelectRef.current && window.canvasTTY.window.isMacOS
      )
      : () => undefined;
    const detachCopyOnSelect = screen
      ? attachTerminalCopyOnSelect(
        screen,
        () => terminal.getSelection(),
        () => copyOnSelectRef.current,
        (text) => window.canvasTTY.clipboard.writeText(text),
        (listener) => {
          const disposable = terminal.onSelectionChange(listener);
          return () => disposable.dispose();
        }
      )
      : () => undefined;
    terminalRef.current = terminal;
    const detachScrollbarCoordinateAdapter = attachTerminalScrollbarCoordinateAdapter(terminal);
    fit();

    const frame = requestAnimationFrame(fit);
    const resizeObserver = new ResizeObserver(() => {
      fit();
      pool.viewportChanged();
    });
    resizeObserver.observe(host);
    // Renderer choice: the pool decides which on-screen cards draw with WebGL; the rest keep the DOM renderer.
    const unregisterWebgl = pool.register(session.id, {
      measure: () => host.checkVisibility({ visibilityProperty: true }) ? host.getBoundingClientRect() : null,
      attach: () => enableWebgl(terminal),
      detach: (visible) => disableWebgl(terminal, visible),
      ...(rendererCache ? { setActive: (active: boolean) => {
        if (active) enableWebgl(terminal);
        else parkWebgl(terminal);
      } } : {})
    });

    const queryReplies = terminalQueryReplies(terminal);
    const input = terminal.onData((data) => {
      // Hover focus routes keyboard input locally without reporting a synthetic focus transition to the TUI.
      if (suppressFocusReport.current && (data === TERMINAL_FOCUS_IN || data === TERMINAL_FOCUS_OUT)) return;
      // onData also carries focus, mouse and device reports. Only text (including
      // bracketed paste) should collapse the history panel.
      const text = data.startsWith("\u001b[200~")
        ? data.slice(6).replace(/\u001b\[201~$/, "") : data;
      if (!text.startsWith("\u001b") && /[^\u0000-\u001f\u007f]/.test(text)) {
        window.dispatchEvent(new CustomEvent("canvastty:terminal-input", { detail: { sessionId: session.id } }));
      }
      terminalRuntime.input(session.id, data, queryReplies.isReply(data));
    });
    // The first terminal card whose xterm is attached and forwards keystrokes: at startup this is a restored
    // session (new sessions cannot exist yet), so this doubles as "restored terminal interactive".
    markBootOnce("restoredTerminalInteractive");
    const titleChange = terminal.onTitleChange((title) => setOscTitle(title.trim() ? title : null));
    const searchResults = searchAddon.onDidChangeResults(({ resultIndex, resultCount }) => {
      setSearchMatches({
        current: resultCount > 0 && resultIndex >= 0 ? resultIndex + 1 : 0,
        total: resultCount
      });
    });
    return () => {
      // No refit on the way out: the card is going away, its PTY size must not change.
      fitRef.current = null;
      restoreRendererTransition();
      unregisterWebgl();
      cancelAnimationFrame(frame);
      detachMouseCoordinateAdapter();
      detachCopyOnSelect();
      detachScrollbarCoordinateAdapter();
      unsubscribe();
      if (terminalWriterRef.current === outputWriter.write) terminalWriterRef.current = null;
      outputWriter.dispose();
      resizeObserver.disconnect();
      input.dispose();
      queryReplies.dispose();
      pinnedScroll.dispose();
      pinnedCursor.dispose();
      pinnedOutput.dispose();
      pinnedVisibility.disconnect();
      document.removeEventListener("visibilitychange", invalidatePinnedLayout);
      pinnedRefresh.dispose();
      if (redrawPendingTimer !== null) window.clearTimeout(redrawPendingTimer);
      if (pinnedFitFrame !== null) cancelAnimationFrame(pinnedFitFrame);
      if (pinnedInputRefreshRef.current === invalidatePinnedLayout) pinnedInputRefreshRef.current = null;
      host.classList.remove("terminal-card__surface--pinned-input");
      host.style.removeProperty("--pinned-input-height");
      pinnedInput.remove();
      renderedPinnedInput = null;
      titleChange.dispose();
      searchResults.dispose();
      fileLinks.dispose();
      searchAddonRef.current = null;
      resize.dispose();
      if (terminalRef.current === terminal) terminalRef.current = null;
      detachRedrawViewport();
      restoreSelectionRedraws();
      rendererCache?.dispose();
      if (rendererCacheRef.current === rendererCache) rendererCacheRef.current = null;
      terminal.dispose();
    };
  }, [session.id, terminalEngine]);

  useEffect(() => {
    const onFontsChanged = (event: Event): void => {
      const detail = (event as CustomEvent<{ monoFontStack?: string }>).detail;
      const nextFont = detail?.monoFontStack
        || getComputedStyle(document.documentElement).getPropertyValue("--font-mono").trim()
        || '"JetBrains Mono", "Cascadia Code", monospace';
      ghosttySurfaceRef.current?.setFontFamily(nextFont);
      const terminal = terminalRef.current;
      if (!terminal) return;
      if (terminal.options.fontFamily !== nextFont) {
        terminal.options.fontFamily = nextFont;
        terminal.refresh(0, Math.max(0, terminal.rows - 1));
      }
    };
    window.addEventListener("canvastty-fonts-changed", onFontsChanged);
    return () => window.removeEventListener("canvastty-fonts-changed", onFontsChanged);
  }, []);

  useEffect(() => {
    const terminal = terminalRef.current;
    const host = terminalHost.current;
    if (terminalEngine === "ghostty" || !hasAsciiBackground || !terminal || !host) return;
    let disposed = false;
    let detach = () => {};
    import("./terminalTextBackdrop").then((module) => {
      if (!disposed && terminalRef.current === terminal && host.isConnected) {
        detach = module.attachTerminalTextBackdrop(terminal, host);
      }
    });
    return () => { disposed = true; detach(); };
  }, [session.id, terminalEngine, hasAsciiBackground, backgroundReadability, backgroundReadabilityStrength, lifecycle]);

  useEffect(() => {
    const nextTheme = terminalTheme(palette, pixelSkinTheme, hasAsciiBackground);
    ghosttySurfaceRef.current?.setTheme(
      nextTheme,
      hasAsciiBackground && backgroundReadability,
      backgroundReadabilityStrength / 100
    );
    const terminal = terminalRef.current;
    if (terminal) {
      terminal.options.theme = nextTheme;
      terminal.refresh(0, terminal.rows - 1);
    }
  }, [palette, pixelSkinTheme, hasAsciiBackground, backgroundReadability, backgroundReadabilityStrength]);

  useEffect(() => {
    const terminal = terminalRef.current;
    if (!terminal) return;
    terminal.options.macOptionClickForcesSelection = copyOnSelect;
    terminal.options.altClickMovesCursor = !(copyOnSelect && window.canvasTTY.window.isMacOS);
  }, [copyOnSelect]);

  const enableWebgl = (terminal: Terminal): boolean => {
    if (asciiBackgroundRef.current) return false;
    if (webglAddonRef.current) {
      if (terminal.element?.dataset.renderer === "webgl") return true;
      const transitionElement = beginRendererTransition(terminal);
      rendererCacheRef.current?.webgl(webglAddonRef.current);
      terminal.element?.setAttribute("data-renderer", "webgl");
      if (transitionElement) revealRendererTransition(terminal, transitionElement);
      return true;
    }
    const transitionElement = beginRendererTransition(terminal);
    // WebglAddon takes no transparency argument in 0.19.0: it reads the stored
    // terminal options, and this terminal is constructed with allowTransparency,
    // so cell backgrounds stay transparent and the card's palette background
    // keeps showing through the canvas exactly as it does in the DOM renderer.
    const webgl = new WebglAddon();
    webgl.onContextLoss(() => {
      // GPU context gone and not restored: drop the renderer, xterm falls back to the DOM renderer with
      // the buffer intact, and the pool keeps this card off WebGL for a while.
      if (webglAddonRef.current !== webgl) return;
      disableWebgl(terminal);
      webglContextPool().contextLost(session.id);
    });
    try {
      terminal.loadAddon(webgl);
    } catch {
      // WebGL2 unavailable — stay on the DOM renderer.
      rendererCacheRef.current?.release(webgl);
      webgl.dispose();
      restoreRendererTransition();
      return false;
    }
    webglAddonRef.current = webgl;
    terminal.element?.setAttribute("data-renderer", "webgl");
    // Keep the DOM-fitted cols/rows instead of inflating cols to WebGL's pixel-snapped
    // cell width: crossing WEBGL_MAX_SCALE or moving pool slots then avoids SIGWINCH redraws.
    if (transitionElement) revealRendererTransition(terminal, transitionElement);
    return true;
  };

  const parkWebgl = (terminal: Terminal): void => {
    if (!webglAddonRef.current || terminal.element?.dataset.renderer !== "webgl") return;
    const transitionElement = beginRendererTransition(terminal);
    rendererCacheRef.current?.dom();
    terminal.element?.setAttribute("data-renderer", "dom");
    fitRef.current?.();
    if (transitionElement) revealRendererTransition(terminal, transitionElement);
  };

  const disableWebgl = (terminal: Terminal, visible = true): void => {
    const webgl = webglAddonRef.current;
    if (!webgl) return;
    const transitionElement = visible && fitRef.current && !asciiBackgroundRef.current
      && terminal.element?.dataset.renderer === "webgl" ? beginRendererTransition(terminal) : null;
    webglAddonRef.current = null;
    // The WebGL canvas is the one xterm-screen child without a layer class (the link layer is a 2D canvas).
    const canvas = terminal.element?.querySelector<HTMLCanvasElement>(".xterm-screen > canvas:not([class])");
    rendererCacheRef.current?.release(webgl);
    webgl.dispose();
    terminal.element?.setAttribute("data-renderer", "dom");
    // WebGL snaps the cell width down to whole device pixels, so its cells can be narrower than the DOM
    // renderer's. A grid fitted while on WebGL may then be too wide for DOM: fit again.
    fitRef.current?.();
    if (transitionElement) revealRendererTransition(terminal, transitionElement);
    // Disposing the addon drops the canvas but not its context, which counts against Chromium's
    // per-renderer limit until it is collected. Lose it now so the slot is really free. getContext
    // returns the canvas's existing context here; it creates nothing.
    try {
      canvas?.getContext("webgl2")?.getExtension("WEBGL_lose_context")?.loseContext();
    } catch {
      // Already lost.
    }
  };

  useEffect(() => {
    if (terminalEngine === "ghostty") return;
    // The pool gives WebGL to on-screen cards in priority order. Above WEBGL_MAX_SCALE the canvas raster
    // would be an upscale, and in summary mode the terminal is not drawn, so those cards stay on DOM.
    // ASCII scenes keep their existing DOM renderer path.
    webglContextPool().update(session.id, { eligible: !hasAsciiBackground && !summaryMode && webglScaleAllowed, focused });
  }, [session.id, terminalEngine, focused, summaryMode, webglScaleAllowed, hasAsciiBackground]);

  useEffect(() => {
    if (terminalEngine === "ghostty") return;
    // Moving or resizing the card changes what it covers on screen.
    webglContextPool().viewportChanged();
  }, [terminalEngine, position, size]);

  // The card's surface lifecycle: suspended while it draws no terminal (summary thumbnail, HOME editing).
  // Off-screen and minimized cards stay live on purpose: the main process can replay only its scrollback
  // ring (smaller than xterm's scrollback), so a long unattended stretch would cost the card real history.
  const deliveryGate = useRef<SurfaceGate | null>(null);
  useEffect(() => {
    const gate = createTerminalDeliveryGate(terminalRuntime, session.id);
    deliveryGate.current = gate;
    return () => {
      gate.dispose();
      if (deliveryGate.current === gate) deliveryGate.current = null;
    };
  }, [session.id]);
  useEffect(() => {
    deliveryGate.current?.set(lifecycle);
    const live = surfaceIsLive(lifecycle);
    const ghostty = ghosttySurfaceRef.current;
    if (ghostty) {
      ghostty.setLive(live);
      if (live) {
        pinnedInputRefreshRef.current?.();
        const frame = requestAnimationFrame(() => fitRef.current?.());
        return () => cancelAnimationFrame(frame);
      }
      return;
    }
    // The suspended surface hides xterm's screen so its IntersectionObserver pauses painting;
    // output still advances the parser and scrollback. Keep the host's geometry for fitting.
    const terminal = terminalRef.current;
    if (!terminal) return;
    terminal.options.cursorBlink = live;
    if (live) {
      pinnedInputRefreshRef.current?.();
      // A terminal first opened while suspended may not have measured its cells yet.
      const frame = requestAnimationFrame(() => fitRef.current?.());
      return () => cancelAnimationFrame(frame);
    }
  }, [session.id, terminalEngine, lifecycle]);

  useEffect(() => {
    if (!surfaceIsLive(lifecycle)) restoreRendererTransition();
  }, [lifecycle]);

  useEffect(() => {
    const ghostty = ghosttySurfaceRef.current;
    const terminal = terminalRef.current;
    if (!ghostty && !terminal) return;
    suppressFocusReport.current = focusChangeSource === "hover";
    if (focused && !renaming && !summaryMode) {
      ghostty?.focus();
      terminal?.focus();
    } else if (!focused) {
      ghostty?.blur();
      terminal?.blur();
      renameInput.current?.blur();
    }
    suppressFocusReport.current = false;
  }, [focusChangeSource, focusRevision, focused, renaming, summaryMode, terminalEngine]);

  useEffect(() => {
    searchOpenRef.current = searchOpen;
  }, [searchOpen]);

  useEffect(() => {
    // The overlay is the only thing receiving keystrokes while it is open.
    if (searchOpen) {
      searchInputRef.current?.focus();
      searchInputRef.current?.select();
    }
  }, [searchOpen]);

  useEffect(() => {
    // Semantic zoom replaces the surface with a thumbnail and unmounts the overlay.
    if (summaryMode) closeSearch();
  }, [summaryMode]);

  const bindRenameInput = useCallback((input: HTMLInputElement | null): void => {
    renameInput.current = input;
    if (!input) return;
    // Seed the field exactly once, from the title visible when the rename
    // started. Deliberately not a `defaultValue` prop: React re-syncs that
    // attribute on every render, which would overwrite an untouched field when
    // the shell reports a new OSC title while the user is editing.
    const initial = visibleTitleRef.current;
    renameInitial.current = initial;
    renameClosed.current = false;
    input.value = initial;
    ghosttySurfaceRef.current?.blur();
    terminalRef.current?.blur();
    input.focus({ preventScroll: true });
    input.select();
  }, []);

  const flushDuoDrag = (): void => {
    const stream = duoDragStream.current;
    if (!stream.active || stream.inFlight || stream.timer || !stream.latestPos) return;
    const wait = 65 - (performance.now() - stream.lastSentAt);
    if (wait > 0) {
      stream.timer = setTimeout(() => {
        stream.timer = null;
        flushDuoDrag();
      }, wait);
      return;
    }
    const point = stream.latestPos;
    stream.latestPos = null;
    if (stream.lastSentPos && Math.hypot(point.x - stream.lastSentPos.x, point.y - stream.lastSentPos.y) < 1) return;
    const view = duoWorkspace.get();
    if (!view.connected || !view.reply?.state.role || view.reply.state.role === "idle") return;
    stream.inFlight = true;
    stream.lastSentAt = performance.now();
    stream.lastSentPos = point;
    void duoWorkspace.command({ action: "drag", cardId: session.id, active: true, x: point.x, y: point.y })
      .catch(() => undefined)
      .finally(() => {
        stream.inFlight = false;
        flushDuoDrag();
      });
  };

  const stopDuoDragStream = (): void => {
    const stream = duoDragStream.current;
    if (stream.timer) {
      clearTimeout(stream.timer);
      stream.timer = null;
    }
    stream.latestPos = null;
    stream.lastSentPos = null;
    if (!stream.active) return;
    stream.active = false;
    const view = duoWorkspace.get();
    if (view.connected && view.reply?.state.role && view.reply.state.role !== "idle") {
      void duoWorkspace.command({ action: "drag", cardId: session.id, active: false }).catch(() => undefined);
    }
  };

  const startDrag = (event: React.PointerEvent<HTMLElement>): void => {
    if (event.button !== 0 || (event.target as HTMLElement).closest("button, input")) return;
    if (remoteDragRef.current) return;
    try { event.currentTarget.setPointerCapture(event.pointerId); } catch {}
    dragState.current = {
      pointerId: event.pointerId,
      startClient: { x: event.clientX, y: event.clientY },
      startBounds: liveBounds.current,
      snapTargets: snapEnabled ? getSnapTargets() : []
    };
    const view = duoWorkspace.get();
    if (view.connected && view.reply?.state.role && view.reply.state.role !== "idle") {
      const stream = duoDragStream.current;
      stream.active = true;
      stream.lastSentAt = 0;
      stream.lastSentPos = null;
      stream.latestPos = liveBounds.current.position;
      flushDuoDrag();
    }
  };

  const drag = (event: React.PointerEvent<HTMLElement>, final = false): void => {
    const state = dragState.current;
    if (!state || state.pointerId !== event.pointerId) return;
    // A buttonless move is a hover, not a drag.
    if (event.buttons === 0 && !final) return;
    const rawPosition = {
      x: state.startBounds.position.x + (event.clientX - state.startClient.x) / camera.get().zoom,
      y: state.startBounds.position.y + (event.clientY - state.startClient.y) / camera.get().zoom
    };
    const nextPosition = snapEnabled
      ? snapMove(rawPosition, state.startBounds.size, state.snapTargets)
      : rawPosition;
    applyLiveBounds({ position: nextPosition, size: state.startBounds.size });
    if (!final && duoDragStream.current.active) {
      duoDragStream.current.latestPos = nextPosition;
      flushDuoDrag();
    }
  };

  const endDrag = (event: React.PointerEvent<HTMLElement>): void => {
    const state = dragState.current;
    if (!state || state.pointerId !== event.pointerId) return;
    if (event.type === "pointercancel") {
      cancelDrag(event);
      return;
    }
    drag(event, true);
    dragState.current = null;
    stopDuoDragStream();
    finishGesture(state.startBounds);
  };

  // A group drag takes pointer capture without a pointerup; drop local state and restore
  // the pre-drag bounds so the group preview is not doubled. Any other capture loss or
  // pointercancel (e.g. macOS trackpad/window edge release) commits the last valid live bounds
  // without applying synthetic cancel coordinates.
  const cancelDrag = (event?: React.PointerEvent<HTMLElement>): void => {
    const state = dragState.current;
    if (!state || (event && state.pointerId !== event.pointerId)) return;
    dragState.current = null;
    stopDuoDragStream();
    if (isGroupDragCapture(event)) {
      const restore = deferredBounds.current ?? state.startBounds;
      deferredBounds.current = null;
      applyLiveBounds(restore);
      return;
    }
    if (boundsChanged(state.startBounds, liveBounds.current)) {
      deferredBounds.current = null;
      onBoundsChange(session.id, liveBounds.current);
      return;
    }
    if (!resizeState.current && deferredBounds.current) {
      const next = deferredBounds.current;
      deferredBounds.current = null;
      applyLiveBounds(next);
    }
  };

  const cancelResize = (event?: React.PointerEvent<HTMLDivElement>): void => {
    const state = resizeState.current;
    if (!state || (event && state.pointerId !== event.pointerId)) return;
    resizeState.current = null;
    if (boundsChanged(state.startBounds, liveBounds.current)) {
      deferredBounds.current = null;
      onBoundsChange(session.id, liveBounds.current);
      return;
    }
    if (!dragState.current && deferredBounds.current) {
      const next = deferredBounds.current;
      deferredBounds.current = null;
      applyLiveBounds(next);
    }
  };

  const startResize = (event: React.PointerEvent<HTMLDivElement>, direction: ResizeDirection): void => {
    if (event.button !== 0 || remoteDragRef.current) return;
    event.preventDefault();
    event.stopPropagation();
    try { event.currentTarget.setPointerCapture(event.pointerId); } catch {}
    resizeState.current = {
      pointerId: event.pointerId,
      direction,
      startClient: { x: event.clientX, y: event.clientY },
      startBounds: liveBounds.current,
      snapTargets: snapEnabled ? getSnapTargets() : []
    };
  };

  const resizeCard = (event: React.PointerEvent<HTMLDivElement>, final = false): void => {
    const state = resizeState.current;
    if (!state || state.pointerId !== event.pointerId) return;
    // A buttonless move is a hover, not a resize.
    if (event.buttons === 0 && !final) return;
    event.preventDefault();
    event.stopPropagation();
    const deltaX = (event.clientX - state.startClient.x) / camera.get().zoom;
    const deltaY = (event.clientY - state.startClient.y) / camera.get().zoom;
    const raw: SessionBounds = {
      position: {
        x: state.startBounds.position.x + (state.direction.includes("w") ? deltaX : 0),
        y: state.startBounds.position.y + (state.direction.includes("n") ? deltaY : 0)
      },
      size: {
        width: state.startBounds.size.width
          + (state.direction.includes("e") ? deltaX : 0)
          - (state.direction.includes("w") ? deltaX : 0),
        height: state.startBounds.size.height
          + (state.direction.includes("s") ? deltaY : 0)
          - (state.direction.includes("n") ? deltaY : 0)
      }
    };
    const constrained = constrainResize(raw, state.direction);
    applyLiveBounds(snapEnabled ? snapResize(constrained, state.direction, state.snapTargets) : constrained);
  };

  const endResize = (event: React.PointerEvent<HTMLDivElement>): void => {
    const state = resizeState.current;
    if (!state || state.pointerId !== event.pointerId) return;
    if (event.type === "pointercancel") {
      cancelResize(event);
      return;
    }
    event.stopPropagation();
    resizeCard(event, true);
    resizeState.current = null;
    finishGesture(state.startBounds);
  };

  const applyLiveBounds = (bounds: SessionBounds): void => {
    liveBounds.current = bounds;
    setPosition(bounds.position);
    setSize(bounds.size);
  };

  const finishGesture = (startBounds: SessionBounds): void => {
    if (boundsChanged(startBounds, liveBounds.current)) {
      deferredBounds.current = null;
      onBoundsChange(session.id, liveBounds.current);
    } else if (deferredBounds.current) {
      if (!dragState.current && !resizeState.current) {
        const next = deferredBounds.current;
        deferredBounds.current = null;
        applyLiveBounds(next);
      }
    } else {
      onBoundsChange(session.id, liveBounds.current);
    }
  };

  const activateSummary = (event: React.MouseEvent<HTMLButtonElement>): void => {
    event.stopPropagation();
    event.currentTarget.closest<HTMLElement>(".terminal-card")?.focus({ preventScroll: true });
    onSelect(session.id);
    if (shouldActivateCanvasFromClick(focusActivation, 1)) onActivate(session);
  };

  const activateSummaryDouble = (event: React.MouseEvent<HTMLButtonElement>): void => {
    event.stopPropagation();
    if (shouldActivateCanvasFromClick(focusActivation, 2)) onActivate(session);
  };

  const activateCard = (event: React.MouseEvent<HTMLElement>): void => {
    if (!shouldActivateCanvasFromClick(focusActivation, 1) || isCardControl(event.target)) return;
    onActivate(session);
  };

  const activateCardDouble = (event: React.MouseEvent<HTMLElement>): void => {
    if (!shouldActivateCanvasFromClick(focusActivation, 2) || isCardControl(event.target)) return;
    onActivate(session);
  };

  const commitRename = async (): Promise<void> => {
    if (renameInFlight.current || renameClosed.current) return;
    const { kind, title } = renameCommit({
      previousVisible: renameInitial.current,
      submitted: renameInput.current?.value ?? ""
    });
    if (kind === "unchanged") {
      renameClosed.current = true;
      onRenameEnd();
      return;
    }
    renameInFlight.current = true;
    try {
      await onRename(session.id, title);
      renameClosed.current = true;
      onRenameEnd();
    } finally {
      renameInFlight.current = false;
    }
  };

  const cancelRename = (): void => {
    renameClosed.current = true;
    onRenameEnd();
  };

  const runSearch = (query: string, direction: "next" | "previous", incremental: boolean): void => {
    setSearchQuery(query);
    const ghostty = ghosttySurfaceRef.current;
    if (ghostty) {
      if (!query) {
        ghostty.clearSearch();
        return;
      }
      ghostty.search(query, direction);
      return;
    }
    const addon = searchAddonRef.current;
    if (!addon) return;
    if (!query) {
      addon.clearDecorations();
      setSearchMatches({ current: 0, total: 0 });
      return;
    }
    const options = { incremental, decorations: SEARCH_DECORATIONS };
    if (direction === "next") addon.findNext(query, options);
    else addon.findPrevious(query, options);
  };

  const closeSearch = (): void => {
    setSearchOpen(false);
    setSearchQuery("");
    setSearchMatches({ current: 0, total: 0 });
    ghosttySurfaceRef.current?.clearSearch();
    searchAddonRef.current?.clearDecorations();
    // Hand the keyboard back to the terminal so the next keystrokes reach the PTY.
    if (!renaming && !summaryMode) {
      ghosttySurfaceRef.current?.focus();
      terminalRef.current?.focus();
    }
  };

  const toggleSearch = (): void => {
    if (summaryMode) return;
    if (searchOpen) closeSearch();
    else setSearchOpen(true);
  };

  const searchCount = `${searchMatches.current}/${searchMatches.total}`;
  const terminalActions = (
    <div
      className={`terminal-card__actions${pixelControls ? " terminal-card__actions--pixel" : ""}`}
      style={pixelControls ? {
        left: pixelControls.left,
        top: pixelControls.top,
        width: pixelControls.width,
        height: pixelControls.height,
        "--pixel-control-size": `${pixelControls.buttonSize}px`,
        "--pixel-control-font-size": `${pixelControls.fontSize}px`
      } as React.CSSProperties : undefined}
    >
      {!summaryMode && (
        <button
          className="terminal-card__action terminal-card__action--search"
          type="button"
          onClick={toggleSearch}
          title={t(locale, "terminalSearch")}
          aria-label={t(locale, "terminalSearch")}
        >
          <UiIcon name="search" size="1.23em" />
        </button>
      )}
      {session.exitCode !== null && (
        <button
          className="terminal-card__action terminal-card__action--restart"
          type="button"
          disabled={restarting}
          onClick={() => void restartAction.current()}
          title={`${t(locale, "restartSession")} · ${shortcuts.terminalRestart}`}
          aria-label={t(locale, "restartSession")}
        >
          <UiIcon name={restarting ? "working" : "reload"} size="1.23em" />
        </button>
      )}
      {session.exitCode !== null && session.provider !== "terminal" && (
        <button className="terminal-card__action terminal-card__action--continue" type="button" disabled={restarting}
          onClick={() => void restartAction.current(true)} title={t(locale, "continueSession")} aria-label={t(locale, "continueSession")}>
          <UiIcon name="arrow" size="1.23em" />
        </button>
      )}
      {hasOptions && (
        <button className="terminal-card__action terminal-card__action--options" type="button" aria-haspopup="menu"
          aria-expanded={optionsOpen} disabled={actionRunning} onClick={() => setOptionsOpen((open) => !open)}
          title={t(locale, "cardOptions")} aria-label={t(locale, "cardOptions")}>
          <UiIcon name="sliders-horizontal" size="1.23em" />
        </button>
      )}
      <button className="terminal-card__action terminal-card__action--fullscreen" type="button"
        onClick={(event) => { event.stopPropagation(); onToggleFullscreen(); }}
        title={fullscreen ? t(locale, "exitFullscreen") : t(locale, "enterFullscreen")}
        aria-label={fullscreen ? t(locale, "exitFullscreen") : t(locale, "enterFullscreen")}>
        <UiIcon name={fullscreen ? "restore" : "maximize"} size="1.23em" />
      </button>
      <button className="terminal-card__action terminal-card__action--close" type="button" onClick={() => {
        if (session.environment) setConfirmClose(true);
        else onDispose(session.id);
      }} title={t(locale, "close")} aria-label={t(locale, "close")}><UiIcon name="close" size="1.23em" /></button>
    </div>
  );
  return (
    <article
      ref={card}
      className={`terminal-card terminal-card--${session.provider} ${summaryMode ? "terminal-card--summary" : ""} ${selected || groupSelected ? "terminal-card--selected" : ""} ${session.status === "needs_approval" || session.status === "failed" ? "terminal-card--attention" : ""} ${fullscreen ? "terminal-card--fullscreen" : ""} ${remoteDrag ? "terminal-card--duo-remote-drag" : ""}`}
      data-duo-drag-design={remoteDrag ? (remoteDrag.design ?? (remoteDrag.author === "host" ? "blob" : "circle")) : undefined}
      data-interactive="true"
      data-canvas-layer-id={`terminal:${session.id}`}
      data-canvas-widget-id={terminalCanvasWidgetId(session.id)}
      data-canvas-widget-focusable="true"
      data-canvas-zoom-surface="application"
      data-wheel-owner={summaryMode ? undefined : "local"}
      data-session-id={session.id}
      data-border-skin={borderSkin}
      data-pixel-skin={pixelSkinTheme ? "true" : undefined}
      data-custom-border-skin={customBorderSkin}
      tabIndex={-1}
      onPointerDownCapture={(event) => {
        onSelect(session.id);
        if (!renaming && !summaryMode && !(event.target as HTMLElement).closest("button, input, .terminal-card__skin-drag")) {
          ghosttySurfaceRef.current?.focus();
          terminalRef.current?.focus();
        }
      }}
      onKeyDown={(event) => {
        // Fallback for focus parked on the card itself; the terminal textarea is
        // handled by attachCustomKeyEventHandler, which stops propagation first.
        if (summaryMode || !shouldSearchTerminalOutput(event)) return;
        event.preventDefault();
        event.stopPropagation();
        toggleSearch();
      }}
      onClick={activateCard}
      onDoubleClick={activateCardDouble}
      onDragOver={(event) => {
        if (!event.dataTransfer.types.includes("Files") && !event.dataTransfer.types.includes("application/x-canvastty-file")) return;
        event.preventDefault();
        event.stopPropagation();
        event.dataTransfer.dropEffect = sessionExited.current || renaming ? "none" : "copy";
      }}
      onDrop={async (event) => {
        if (!event.dataTransfer.types.includes("Files") && !event.dataTransfer.types.includes("application/x-canvastty-file")) return;
        event.preventDefault();
        event.stopPropagation();
        const ghostty = ghosttySurfaceRef.current;
        const terminal = terminalRef.current;
        if ((!ghostty && !terminal) || sessionExited.current || renaming) return;
        try {
          const token = event.dataTransfer.types.includes("application/x-canvastty-file")
            ? event.dataTransfer.getData("application/x-canvastty-file") : "";
          const text = token ? await window.canvasTTY.plugins.fileDropText(token)
            : await terminalRuntime.fileDropText(Array.from(event.dataTransfer.files));
          // Resolving a plugin handle crosses IPC; the target may have closed meanwhile.
          if ((ghostty ? ghosttySurfaceRef.current !== ghostty : terminalRef.current !== terminal) || sessionExited.current || renaming) return;
          onSelect(session.id);
          if (ghostty) {
            ghostty.focus();
            ghostty.paste(text);
          } else if (terminal) {
            terminal.focus();
            terminal.paste(text);
          }
        } catch {
          terminalWriterRef.current?.(`\r\n[CanvasTTY] ${t(locale, "terminalFileDropFailed")}\r\n`);
        }
      }}
      style={(() => {
        const summaryBoxWidth = pixelSurfaceBounds
          ? Math.max(0, pixelSurfaceBounds.right - pixelSurfaceBounds.left)
          : size.width;
        const summaryBoxHeight = pixelSurfaceBounds
          ? Math.max(0, pixelSurfaceBounds.bottom - pixelSurfaceBounds.top)
          : Math.max(0, size.height - 54);
        const maxSummaryScale = Math.min(
          2.5,
          Math.max(0.55, (summaryBoxWidth - 44) / 310),
          Math.max(0.55, (summaryBoxHeight - 32) / 136)
        );
        const clampedSummaryScale = `min(var(--terminal-summary-scale, 1), ${maxSummaryScale.toFixed(3)})`;
        return {
          width: size.width,
          height: size.height,
          zIndex: stackIndex,
          transform: `translate(${position.x}px, ${position.y}px)`,
          "--summary-scale": clampedSummaryScale,
          "--summary-content-width": `max(0px, calc(${Math.max(0, summaryBoxWidth - 44)}px / ${clampedSummaryScale}))`,
          "--terminal-background": terminalBackground,
          "--terminal-text-backdrop-strength": backgroundReadabilityStrength / 100,
          "--terminal-foreground": terminalForeground,
          "--pixel-skin-left-inset": `${pixelSurfaceBounds?.left ?? 28}px`,
          "--pixel-skin-right-inset": `${skinSize.width - (pixelSurfaceBounds?.right ?? (skinSize.width - 28))}px`,
          "--pixel-skin-top-inset": `${pixelSurfaceBounds?.top ?? 70}px`,
          "--pixel-skin-bottom-inset": `${skinSize.height - (pixelSurfaceBounds?.bottom ?? (skinSize.height - 58))}px`
        } as React.CSSProperties;
      })()}
    >
      {remoteDrag && !fullscreen && (
        <div className="terminal-card__duo-drag-badge" aria-live="polite">
          <span className="terminal-card__duo-drag-dot" aria-hidden="true" />
          <span>
            {(remoteDrag.nickname || (remoteDrag.author === "host" ? (locale === "ru" ? "Хост" : "Host") : (locale === "ru" ? "Гость" : "Guest")))}
            {" "}
            {locale === "ru" ? "двигает…" : "moving…"}
          </span>
        </div>
      )}
      {fullscreen && !pixelSkinTheme && (
        <button
          className="terminal-card__exit-fullscreen"
          type="button"
          onClick={(event) => { event.stopPropagation(); onToggleFullscreen(); }}
          title={t(locale, "exitFullscreen")}
          aria-label={t(locale, "exitFullscreen")}
        >
          <UiIcon name="close" size="1.2em" />
        </button>
      )}
      <header
        className="terminal-card__header"
        onPointerDown={startDrag}
        onPointerMove={drag}
        onPointerUp={endDrag}
        onPointerCancel={endDrag}
        onLostPointerCapture={cancelDrag}
      >
        <div className="terminal-card__identity">
          <ProviderIcon provider={session.provider} size="small" />
          {renaming ? (
            <input
              ref={bindRenameInput}
              className="terminal-card__rename"
              data-terminal-rename="true"
              autoFocus
              maxLength={80}
              aria-label={t(locale, "renameWindow")}
              onPointerDown={(event) => event.stopPropagation()}
              onBlur={() => void commitRename()}
              onKeyDown={(event) => {
                event.stopPropagation();
                if (event.key === "Enter") {
                  event.preventDefault();
                  void commitRename();
                } else if (event.key === "Escape") {
                  event.preventDefault();
                  cancelRename();
                }
              }}
            />
          ) : (
            <strong title={visibleTitleTooltip}>
              {visibleTitle}
            </strong>
          )}
          {!summaryMode && <DuoTerminalParticipants sessionId={session.id} locale={locale} />}
          {session.role === "orchestrator" && (
            <span className="terminal-card__role" title={t(locale, "orchestratorRoleNote")}>{t(locale, "roleOrchestrator")}</span>
          )}
          {session.role === "orchestrator" && (!claudeCodeMcpEnabled || !grokAcpEnabled || !kimiAcpEnabled) && (
            <span className="terminal-card__role terminal-card__mcp-off" role="note"
              title={[!claudeCodeMcpEnabled && t(locale, "orchestratorClaudeMcpOff"), !grokAcpEnabled && t(locale, "orchestratorGrokAcpOff"), !kimiAcpEnabled && t(locale, "orchestratorKimiAcpOff")].filter(Boolean).join("\n")}>
              {t(locale, "agentTransportsRequired")}
            </span>
          )}
          {session.profile === "auto" && (
            <span className="terminal-card__role" title={t(locale, session.autoDowngraded ? "autoDowngradedNote" : profileNoteKey(session.provider, session.profile) ?? "autoProfileNote")}>
              {t(locale, session.autoDowngraded ? "autoDowngraded" : "autoProfile")}
            </span>
          )}
          {session.profile !== "normal" && session.profile !== "auto" && (
            <span className="terminal-card__role" title={t(locale, profileNoteKey(session.provider, session.profile)
              ?? (session.isolation?.state === "on" ? "bypassInsideIsolation" : "bypassWithoutIsolation"))}>
              {t(locale, PROFILE_LABELS[session.profile])}
            </span>
          )}
          {session.isolation && (
            <span className={`terminal-card__role terminal-card__isolation terminal-card__isolation--${session.isolation.state}`} data-isolation={session.isolation.state}
              title={session.isolation.state === "on" ? t(locale, "isolationOnNote") : session.isolation.reason ?? ""}>
              {t(locale, session.isolation.state === "on" ? "isolationOn" : session.isolation.state === "off" ? "isolationOff"
                : session.isolation.state === "environment" ? "isolationEnvironment" : "isolationUnavailable")}
            </span>
          )}
          {session.configuredMode && (
            <span className="terminal-card__role" title={`${session.configuredMode.mode} · ${session.configuredMode.source}`}>
              {t(locale, "configuredModeBadge")}: {session.configuredMode.mode}
            </span>
          )}
          {session.environment && (
            <span className="terminal-card__environment" title={session.environment.detail ?? `${session.environment.pluginId} · ${session.environment.kind}`}>
              {session.environment.label}
            </span>
          )}
          {pluginDecorations.badges.map((badge) => (
            <span key={badge.pluginId} className={`terminal-card__plugin-badge terminal-card__plugin-badge--${badge.tone}`}
              title={badge.tooltip ?? badge.pluginId}>
              {badge.text}
            </span>
          ))}
        </div>
        {!pixelControls && terminalActions}
      </header>
      <div className={`terminal-card__surface${hasAsciiBackground ? " terminal-card__surface--ascii" : ""}${hasAsciiBackground && backgroundReadability ? " terminal-card__surface--ascii-readable" : ""}`} data-suspended={!surfaceIsLive(lifecycle)} ref={terminalHost}>
        {hasAsciiBackground && (
          <Suspense fallback={null}>
            <AsciiTerminalBackground scene={background} brightness={backgroundBrightness} contrast={backgroundContrast} saturation={backgroundSaturation}
              paused={backgroundPaused || backgroundsSuspended} hidden={backgroundsSuspended} speed={backgroundSpeed} scale={backgroundScale}
              pauseOnOutput={backgroundPauseOnOutput} outputActivity={backgroundOutputActivity} synchronized={backgroundSynchronized}
              focusDimming={backgroundFocusDimming} focused={focused}
              offsetX={backgroundOffsetX} offsetY={backgroundOffsetY} live={surfaceIsLive(lifecycle)} />
          </Suspense>
        )}
      </div>
      {/* The frame stays visible in summary mode; only the terminal surface is suspended. */}
      {pixelSkinTheme && (
        <Suspense fallback={null}><Canvas2DSkinView theme={pixelSkinTheme} status={session.status} artState={pixelArtState}
          width={skinSize.width} height={skinSize.height} detail={pixelDetail} surfaceBounds={pixelSurfaceBounds ?? undefined} paused={!skinAnimationEnabled || hidden} /></Suspense>
      )}
      {pixelSkinTheme && (["top", "right", "bottom", "left"] as const).map((edge) => (
        <div key={edge} className={`terminal-card__skin-drag terminal-card__skin-drag--${edge}`}
          aria-hidden="true" onPointerDown={startDrag} onPointerMove={drag} onPointerUp={endDrag}
          onPointerCancel={endDrag} onLostPointerCapture={cancelDrag} />
      ))}
      {pixelControls && terminalActions}
      {optionsOpen && hasOptions && (
        <div className="terminal-card__menu" role="menu" onKeyDown={(event) => { if (event.key === "Escape") setOptionsOpen(false); }}>
          {onChangeTerminalPadding && (
            <div className="terminal-card__menu-section" role="group" aria-label={t(locale, "terminalPadding")}>
              <span className="terminal-card__menu-heading">{t(locale, "terminalPadding")}</span>
              <div className="terminal-card__menu-presets">
                {([
                  ["none", t(locale, "terminalPaddingNone")],
                  ["comfortable", t(locale, "terminalPaddingComfortable")],
                  ["spacious", t(locale, "terminalPaddingSpacious")],
                  ["custom", t(locale, "terminalPaddingCustom")]
                ] as const).map(([value, label]) => (
                  <button
                    key={value}
                    type="button"
                    className={terminalPadding === value ? "terminal-card__menu-preset terminal-card__menu-preset--active" : "terminal-card__menu-preset"}
                    aria-pressed={terminalPadding === value}
                    onClick={() => void onChangeTerminalPadding({ terminalPadding: value })}
                  >
                    {label}
                  </button>
                ))}
              </div>
              <div className="terminal-card__menu-slider">
                <input
                  type="range"
                  min={0}
                  max={48}
                  step={1}
                  aria-label={t(locale, "terminalPaddingCustomValue")}
                  value={terminalPadding === "none" ? 0 : terminalPadding === "comfortable" ? 12 : terminalPadding === "spacious" ? 20 : terminalPaddingPx}
                  onChange={(event) => void onChangeTerminalPadding({ terminalPadding: "custom", terminalPaddingPx: Number(event.target.value) })}
                />
                <output>{terminalPadding === "none" ? 0 : terminalPadding === "comfortable" ? 12 : terminalPadding === "spacious" ? 20 : terminalPaddingPx} px</output>
              </div>
            </div>
          )}
          {restoreEnabled && (
            <label role="menuitemcheckbox" aria-checked={session.skipRestore === true}>
              <input
                type="checkbox"
                autoFocus
                checked={session.skipRestore === true}
                onChange={(event) => {
                  setOptionsOpen(false);
                  void terminalRuntime.setRestore(session.id, !event.target.checked);
                }}
              />
              {t(locale, "cardSkipRestore")}
            </label>
          )}
          {pluginDecorations.actions.map((action, index) => (
            <button key={`${action.pluginId}:${action.actionId}`} className="terminal-card__menu-action" type="button" role="menuitem"
              autoFocus={!restoreEnabled && index === 0} title={action.pluginName} onClick={() => runPluginAction(action)}>
              {action.title}
            </button>
          ))}
        </div>
      )}
      {actionToast && !summaryMode && (
        <div
          className={`terminal-card__note terminal-card__toast terminal-card__toast--${actionToast.tone}`}
          role="status"
          onPointerDown={(event) => event.stopPropagation()}
          onClick={(event) => event.stopPropagation()}
        >
          <span>{actionToast.message}</span>
          <button
            type="button"
            onClick={(event) => { event.stopPropagation(); setActionToast(null); }}
            aria-label={t(locale, "close")}
          >
            <UiIcon name="close" size="1em" />
          </button>
        </div>
      )}
      {confirmClose && session.environment && (
        <div className="terminal-card__menu terminal-card__confirm" role="alertdialog" aria-label={t(locale, "environmentKeepTitle")}
          onKeyDown={(event) => { if (event.key === "Escape") setConfirmClose(false); }}>
          <strong>{t(locale, "environmentKeepTitle")}</strong>
          <span>{session.environment.label} · {t(locale, "environmentKeepDetail")}</span>
          <div className="terminal-card__confirm-actions">
            <button type="button" autoFocus onClick={() => { setConfirmClose(false); onDispose(session.id, true); }}>{t(locale, "environmentKeep")}</button>
            <button type="button" onClick={() => { setConfirmClose(false); onDispose(session.id, false); }}>{t(locale, "environmentRemove")}</button>
            <button type="button" onClick={() => setConfirmClose(false)}>{t(locale, "cancel")}</button>
          </div>
        </div>
      )}
      {session.gitRisk && !summaryMode && (
        <GitRiskNotice report={session.gitRisk} locale={locale} className="terminal-card__git-risk" />
      )}
      {session.restoreNote && noteDismissed !== session.restoreNote && !summaryMode && (
        <div
          className="terminal-card__note"
          role="status"
          onPointerDown={(event) => event.stopPropagation()}
          onClick={(event) => event.stopPropagation()}
        >
          <span>{t(locale, session.restoreNote === "fresh-shared-folder" ? "restoreNoteSharedFolder"
            : session.restoreNote === "plugin-unavailable" ? "restoreNotePlugin"
              : session.restoreNote === "environment-pending" ? "restoreNoteEnvironmentPending" : "restoreNoteEnvironment")}</span>
          <button
            type="button"
            onClick={(event) => { event.stopPropagation(); setNoteDismissed(session.restoreNote ?? null); }}
            aria-label={t(locale, "close")}
          >
            <UiIcon name="close" size="1em" />
          </button>
        </div>
      )}
      {searchOpen && !summaryMode && (
        <div className="terminal-card__search" role="search">
          <input
            ref={searchInputRef}
            type="text"
            value={searchQuery}
            placeholder={t(locale, "terminalSearchPlaceholder")}
            aria-label={t(locale, "terminalSearchPlaceholder")}
            onChange={(event) => runSearch(event.target.value, "next", true)}
            onKeyDown={(event) => {
              // Keystrokes typed into the search box must never reach the PTY.
              event.stopPropagation();
              if (event.key === "Enter") {
                event.preventDefault();
                runSearch(searchQuery, event.shiftKey ? "previous" : "next", false);
              } else if (event.key === "Escape") {
                event.preventDefault();
                closeSearch();
              }
            }}
          />
          <span className="terminal-card__search-count">{searchCount}</span>
          {/* The chevron asset points down; the square button flips it for "previous". */}
          <button
            type="button"
            title={t(locale, "terminalSearchPrevious")}
            aria-label={t(locale, "terminalSearchPrevious")}
            style={{ transform: "rotate(180deg)" }}
            onClick={() => runSearch(searchQuery, "previous", false)}
          >
            <UiIcon name="chevron" size="1em" />
          </button>
          <button
            type="button"
            title={t(locale, "terminalSearchNext")}
            aria-label={t(locale, "terminalSearchNext")}
            onClick={() => runSearch(searchQuery, "next", false)}
          >
            <UiIcon name="chevron" size="1em" />
          </button>
          <button
            type="button"
            title={t(locale, "terminalSearchClose")}
            aria-label={t(locale, "terminalSearchClose")}
            onClick={closeSearch}
          >
            <UiIcon name="close" size="1em" />
          </button>
        </div>
      )}
      <button
        className="terminal-card__summary"
        type="button"
        onClick={activateSummary}
        onDoubleClick={activateSummaryDouble}
        title={visibleTitle}
        aria-label={visibleTitle}
        data-focus-activation={focusActivation}
      >
        <div className="terminal-card__summary-content">
          <ProviderIcon provider={session.provider} size="large" />
          <div className="terminal-card__summary-copy">
            <strong>{visibleTitle}</strong>
            {summaryMode && <DuoTerminalParticipants sessionId={session.id} locale={locale} inSummary />}
            <span className="terminal-card__summary-status">{sessionStatusLabel(locale, session.status, session.provider)}</span>
          </div>
        </div>
      </button>
      {RESIZE_DIRECTIONS.map((direction) => (
        <div
          key={direction}
          className={`terminal-card__resize-handle terminal-card__resize-handle--${direction}`}
          aria-hidden="true"
          onPointerDown={(event) => startResize(event, direction)}
          onPointerMove={resizeCard}
          onPointerUp={endResize}
          onPointerCancel={endResize}
          onLostPointerCapture={cancelResize}
        />
      ))}
    </article>
  );
}

function terminalTheme(palette: PaletteId, pixelSkin: string | null = null, ascii = false): { background: string; foreground: string; cursor: string; selectionBackground: string } {
  const background = pixelSkin || ascii ? "#00000000" : palette === "night" ? "#171a24" : "#202430";
  return {
    background,
    foreground: "#f7f4ec",
    cursor: palette === "lilac" ? "#bfc9ee" : "#b8cf99",
    selectionBackground: "#7b789966"
  };
}

function isCardControl(target: EventTarget): boolean {
  return target instanceof Element && Boolean(target.closest("button, input, .terminal-card__menu, .terminal-card__note, .terminal-card__resize-handle"));
}


function DuoTerminalParticipants({ sessionId, locale, inSummary = false }: { sessionId: string; locale: string; inSummary?: boolean }) {
  const viewer = useDuoStore(duoWorkspace.subscribe, () => duoWorkspace.get().reply?.state.role);
  const participant = useDuoStore(duoWorkspace.subscribe, () => {
    const view = duoWorkspace.get();
    if (!view.connected) return undefined;
    return view.reply?.snapshot?.cards.find(card => card.id === sessionId)?.participant;
  });
  const focusedBy = useDuoStore(duoWorkspace.subscribe, () => {
    const view = duoWorkspace.get();
    const names = view.connected && view.reply?.snapshot?.cards.find(card => card.id === sessionId)?.focusedBy;
    return names ? names.map(name => name === "host" ? (locale === "ru" ? "Хост" : "Host") : name === "guest" ? (locale === "ru" ? "Гость" : "Guest") : name).join(", ") : "";
  });
  if (!participant && !focusedBy) return null;
  const ru = locale === "ru";
  const ownerLabel = participant === viewer ? (ru ? "Мой терминал" : "My terminal")
    : participant === "previous-guest" ? (ru ? "Терминал предыдущего гостя" : "Previous guest’s terminal")
    : participant === "guest" ? (ru ? "Терминал гостя" : "Guest terminal") : (ru ? "Терминал хоста" : "Host terminal");
  const badges = <>
    {participant && <span className="terminal-card__role duo-terminal-owner" data-duo-participant={participant}
      title={ru ? "Кто создал терминал" : "Terminal creator"}><span className="duo-terminal-owner__label">{ownerLabel}</span></span>}
    {focusedBy && <span className="terminal-card__role duo-terminal-focus" title={focusedBy}>{focusedBy}</span>}
  </>;
  return inSummary ? <div className="terminal-card__summary-badges">{badges}</div> : badges;
}
