import type { AgentAccountProfile } from "../../../../shared/contracts";
import { DuoCanvasCursors } from "../duo/DuoCanvasCursors";
import type { SettingsDestination } from "../settings/settingsNavigation";
import { WallpaperView } from "../skins/WallpaperView";
import { isWallpaperId } from "../../../../shared/wallpaper";
import { SkinMediaView } from "../skins/SkinMediaView";
import { Suspense, lazy, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";

import type { MutableRefObject } from "react";
import { BUNDLED_CANVAS_BACKGROUND_IDS } from "../../../../shared/contracts";
import type {
  AgentProviderId,
  AgentChatHistoryItem,
  AppSettings,
  BrowserCanvasState,
  BrowserSnapshot,
  BrowserViewportClipBounds,
  CameraState,
  CanvasMaterial,
  CanvasOverlayPlacement,
  CanvasRegion,
  HomeGridSize,
  HomeWidgetPlacement,
  InstalledPlugin,
  LimitsSnapshot,
  MaterialHandoff,
  MaterialRemark,
  Point,
  ProviderId,
  RadialLauncherItemId,
  RemarkAnchor,
  RemarkDraft,
  SessionBounds,
  SessionSnapshot,
  Size,
  StickyNote
} from "../../../../shared/contracts";
import { UiIcon } from "../../components/UiIcon";
import { t } from "../../lib/i18n";
import { displayCanvasNavigationBinding, displayShortcutBinding, isRenameInputTarget, isShortcutCaptureTarget, matchesPhysicalOrLayoutKey, matchesShortcut, shouldKeepNativeKeyboardInput } from "../../lib/shortcuts";
import type { FileBrowserCardProps } from "../files/FileBrowserCard";
import type { DuoSharedFolder } from "../../../../shared/canvasDuo";
import { fileCardRuntimeFor, type FileCardRuntimeState } from "../files/fileCardRuntime";
import { attentionQueuePlacement, attentionSessions } from "../home/attentionQueue";
import type { LimitsLoadState } from "../home/homeModel";
import { homeGridPixelSize, homeLayoutFitsGrid } from "../home/homeLayout";
import { HomeZone } from "../home/HomeZone";
import { SessionFailureDetails, sessionFailureDetails } from "../home/SessionFailureDetails";
import { sessionStatusLabel } from "../../lib/sessionStatus";
import { sessionStatusTone } from "../../lib/sessionStatusTone";
import { RadialLauncher } from "../launcher/QuickRadialMenu";
import { StickyNoteCard } from "../notes/StickyNoteCard";
const MaterialCard = lazy(() => import("../materials/MaterialCard").then((module) => ({ default: module.MaterialCard })));
import { remarkDrawable, remarkPickable, type MaterialCommand } from "../materials/materialCardModel";
import { remarkNeedsWork } from "../materials/materialRemarksModel";
import { RemarkPopover } from "../materials/RemarkPopover";
import { useRemarkDraft } from "../materials/useRemarkDraft";
import { stickyNoteAtPoint } from "../notes/stickyNoteBounds";
import { PluginCanvasCard } from "../plugins/PluginCanvasCard";
import { TerminalCard } from "../terminal/TerminalCard";
import { transparencyFor } from "../../../../shared/windowTransparency";
import { PersistentTerminalCardHost } from "../terminal/PersistentTerminalCardHost";
import { shouldTogglePixelSkinMasterView } from "../terminal/terminalShortcuts";
import { isPixelSkinThemeId } from "../skins/skinCatalog";
import { isPixelSkinPackId, usePixelSkinPackAsset } from "../skins/SkinAssets";
import { CanvasMinimap } from "./CanvasMinimap";
import type { BrowserCanvasHudPanelId } from "../../../../shared/browserCanvasHud";
import { openHudDialog } from "./browserHudFocus";
import { CanvasHudPanel, HudPointerNavigation } from "./CanvasHudPanel";
import { bindHudInputWindows, returnHudFocusToCanvas } from "./browserHudInputWindows";
import type { WorkspaceBrowserHud } from "./BrowserCanvasHud";
import { AgentChatHistoryHud } from "./AgentChatHistoryHud";
import { CanvasRegionCard } from "./CanvasRegionCard";
import { CanvasRegionMenu } from "./CanvasRegionMenu";
import type { CanvasAutoSortState } from "./canvasAutoSortScope";
import { cameraFittingContent } from "./canvasCameraGeometry";
import { fixedCameraStore, sceneTransform, summaryScaleForZoom, useCameraSelector, type CameraStore } from "./cameraStore";
import {
  clampCanvasMenuPosition,
  routeCanvasContextMenu,
  type CanvasContextHit,
  type CanvasContextMenuKind
} from "./canvasContextRouting";
import {
  CANVAS_REGION_COLORS,
  boundsInsideRegion,
  canvasRegionAtPoint,
  type SessionLaunchPoint,
  translateBounds
} from "./canvasRegions";
import {
  boundsEqual,
  bringCanvasLayerToFront,
  canvasLayersAbove,
  canvasLayerZIndex,
  keepLiveIds,
  pruneToLive,
  reconcileCanvasLayerOrder,
  snapTargetGetters
} from "./canvasStacking";
import type { SnapLayout } from "./canvasStacking";
import {
  acceptsTextInput,
  browserCanvasWidgetId,
  canvasWidgetInDirection,
  canvasWidgetTarget,
  filesCanvasWidgetId,
  pluginCanvasWidgetId,
  terminalCanvasWidgetId,
  type CanvasFocusCandidate,
  type CanvasFocusDirection
} from "./canvasWidgetFocus";
import { boundsIntersect } from "./minimapGeometry";
import {
  browserLayerId,
  filesLayerId,
  materialLayerId,

  noteLayerId,
  parseCanvasLayerId,
  pluginLayerId,
  terminalLayerId
} from "./canvasSelectionGesture";
import { snapMove } from "./snap";
import { useCanvasPointerNavigation } from "./useCanvasPointerNavigation";
import { useCanvasWheelNavigation } from "./useCanvasWheelNavigation";
import { useCanvasWidgetFocus } from "./useCanvasWidgetFocus";
import { useRemarkPopoverRect } from "./useRemarkPopoverRect";
import { webglContextPool } from "../terminal/webglContextPool";
import { preloadWhenIdle, usePreloadedSurface } from "../../lib/preloadedSurface";
import { canvasCommandPaletteSurface, canvasContextMenuSurface } from "./canvasOverlaySurfaces";

const CANVAS_OVERLAY_PLACEMENTS: readonly CanvasOverlayPlacement[] = [
  "top-left",  "top-right",
  "bottom-left",
  "bottom-right"
];

const EMPTY_MARQUEE_SELECTION: ReadonlySet<string> = new Set<string>();
/** How long the windows an auto-sort moved keep their outline, unless the next press clears it. */
const AUTO_SORT_MARK_MS = 4_000;
const NO_AUTO_SORT: CanvasAutoSortState = { mode: null, undo: null };
const NO_SNAP_TARGETS = (): readonly SessionBounds[] => [];
/** The fullscreen layer is outside the scene: its card always draws at scale 1. */
const FULLSCREEN_CAMERA = fixedCameraStore({ x: 0, y: 0, zoom: 1 });

const CANVAS_FOCUS_ARROWS: Readonly<Record<string, CanvasFocusDirection | undefined>> = {
  focusUp: "up",
  focusDown: "down",
  focusLeft: "left",
  focusRight: "right"
};

/** What the workspace does for a terminal card; the card gets stable functions that call the latest of these. */
interface TerminalCardHandlers {
  activate(selectedSession: SessionSnapshot, fullscreen: boolean): void;
  select(id: string, fullscreen: boolean): void;
  toggleFullscreen(id: string): void;
  rename(id: string, title: string): Promise<void>;
  renameEnd(): void;
  boundsChange(id: string, bounds: SessionBounds): void;
  restart(id: string, resume?: boolean): Promise<void>;
  dispose(id: string, keepEnvironmentData?: boolean): void;
  openUrl(url: string): void;
}

/** A group drag's commit basis, frozen once when the press activates: the pressed layer's start
 * bounds plus every member's, so nothing the gesture itself previews can feed back into it. */
type GroupDragBasis = {
  layerId: string;
  anchor: SessionBounds;
  members: ReadonlyMap<string, SessionBounds>;
};

type CanvasMenuState = {
  kind: CanvasContextMenuKind;
  position: Point;
  worldPoint: Point;
  targetId?: string;
};

type RegionEditorState = {
  mode: "create";
  focus: "title" | "color";
  position: Point;
  worldPoint: Point;
} | {
  mode: "edit";
  focus: "title" | "color";
  position: Point;
  regionId: string;
};

type RegionMovePreview = {
  regionId: string;
  startBounds: SessionBounds;
  currentBounds: SessionBounds;
  sessionBounds: ReadonlyMap<string, SessionBounds>;
  pluginBounds: ReadonlyMap<string, SessionBounds>;
  browserBounds: SessionBounds | null;
  noteBounds: ReadonlyMap<string, SessionBounds>;
  fileCardBounds: ReadonlyMap<string, SessionBounds>;
  materialBounds: ReadonlyMap<string, SessionBounds>;

};

interface WorkspaceCanvasProps {
  onBrowserHudChange(workspace: WorkspaceBrowserHud | null): void;
  hudSnapshotRects: readonly BrowserViewportClipBounds[] | null;
  sharedWorkspace?: boolean;
  sharedDocument?: boolean;
  duoSharedFolders?: readonly DuoSharedFolder[];
  duoCursorEnabled?: boolean;
  terminalRuntime?: import("../../../../shared/contracts").CanvasTTYApi["terminal"];
  settings: AppSettings;
  backgroundsSuspended?: boolean;
  /**
   * False for the first frame after startup: restored terminals (xterm), plugin canvas iframes and the browser card
   * mount right after that frame was painted, so HOME and the canvas show without waiting for them. Their layout
   * (layers, snap targets, the HOME session list) is known from the start. Defaults to true.
   */
  surfacesMounted?: boolean;
  mediaData: string | null;
  sessions: SessionSnapshot[];
  limits: LimitsSnapshot | null;
  limitsLoadState: LimitsLoadState;
  limitAccountProfiles?: readonly Pick<AgentAccountProfile, "id" | "provider" | "name" | "limitsEnabled" | "executableOnly">[];
  plugins: InstalledPlugin[];
  browser: BrowserSnapshot;
  browserViewVisible: boolean;
  homeEditing: boolean;
  /** The canvas camera; the workspace does not render when it moves (see cameraStore). */
  camera: CameraStore;
  onCameraChange(camera: CameraState): void;
  onGoHome(): void;
  onOpenSettings(target?: SettingsDestination): void;
  onHomeTimeEditorPresenceChange?(present: boolean): void;
  onOpenShortcutReference(): void;
  onOpenAgent(provider: AgentProviderId, position?: SessionLaunchPoint): void;
  onOpenContainers?(position?: SessionLaunchPoint): void;
  onOpenTerminal(position?: SessionLaunchPoint): void;
  onOpenBrowser(position?: Point): void;
  onOpenExplorer(): void;
  onCancelHomeEdit(): void;
  onOpenTerminalUrl(url: string): void;
  onFocusSession(session: SessionSnapshot): void;
  onResumeHistory(item: AgentChatHistoryItem, position: Point): Promise<SessionSnapshot>;
  activeSessionId: string | null;
  browserSelected: boolean;
  renamingSessionId: string | null;
  closeRequestedSessionId: string | null;
  fullscreenSessionId: string | null;
  onToggleFullscreen(id: string): void;
  onSelectSession(id: string): void;
  onSelectBrowser(): void;
  onClearCanvasSelection(): void;
  onRenameSession(id: string, title: string): Promise<void>;
  onRenameEnd(): void;
  onCloseRequestHandled(): void;
  onRequestMedia(): Promise<void>;
  onRemoveMedia(): Promise<void>;
  onHomeSettingsChange(patch: Partial<AppSettings>): Promise<void>;
  onHomeLayoutChange(layout: HomeWidgetPlacement[]): void;
  onHomeGridSizeChange(gridSize: HomeGridSize): void;
  onFinishHomeEdit(): void;
  onResetHomeLayout(): void;
  onPluginError(message: string): void;
  onPluginCanvasBoundsChange(id: string, bounds: SessionBounds): void;
  onDisposePluginCanvas(id: string): void;
  onFocusPluginCanvas(id: string): void;
  onSessionBoundsChange(id: string, bounds: SessionBounds): void;
  onRestartSession(id: string, resume?: boolean): Promise<void>;
  onDisposeSession(id: string, keepEnvironmentData?: boolean): void;
  onBrowserBoundsChange(bounds: BrowserCanvasState): void;
  onFocusBrowser(): void;
  onCloseBrowser(): void;
  onCreateCanvasRegion(region: CanvasRegion): void;
  onChangeCanvasRegion(region: CanvasRegion): void;
  onCanvasRegionBoundsChange(id: string, bounds: SessionBounds, interaction: "move" | "resize"): void;
  onDeleteCanvasRegion(id: string): void;
  onCreateStickyNote(note: StickyNote): void;
  onStickyNoteBoundsChange(id: string, bounds: SessionBounds): void;
  onStickyNoteTextChange(id: string, text: string): void;
  onDeleteStickyNote(id: string): void;
  fileCardState: Readonly<Record<string, FileCardRuntimeState>>;
  onOpenFiles(position?: Point): void;
  onFocusFileCard(id: string): void;
  onFileCardBoundsChange(id: string, bounds: SessionBounds): void;
  onCloseFileCard(id: string): void;
  onChooseFileFolder(id: string): void;
  onOpenFileDirectory(id: string, relativePath: string): void;
  onNavigateFileFolder(id: string, path: string): void;
  onPlaceFile(id: string, relativePath: string): void;
  onOpenFile(id: string, relativePath: string): void;
  onFileQuickOpen(id: string, query: string): void;
  onOpenLink(href: string): void;
  materials: readonly CanvasMaterial[];
  onAddMaterialFiles(files: File[], point: Point): void;
  onPickMaterials(point: Point): void;
  onPasteMaterials(point: Point): void;
  onMaterialBoundsChange(id: string, bounds: SessionBounds): void;
  onMaterialBoundsChangeBatch(entries: { id: string; bounds: SessionBounds }[]): void;
  onRemoveMaterial(id: string): void;
  onMaterialCommand(id: string, command: MaterialCommand): void;
  remarks: readonly MaterialRemark[];
  handoffs: readonly MaterialHandoff[];
  onAddRemark(draft: RemarkDraft): Promise<boolean>;
  onRemarkAction(remarkId: string, action: "delete"): void;
  onSendMaterialRemarks(materialId: string): void;
  onSendAllRemarks(): void;
}

// The Files card and its rich renderers (react-markdown / rehype / lowlight) are
// kept out of the startup bundle: lazy-load the card so its weight is fetched
// only when a Files card exists (see tests/renderer-bundle-splitting.test.mjs).
const FileBrowserCard = lazy(() => import("../files/FileBrowserCard").then((module) => ({ default: module.FileBrowserCard })));
const BrowserCard = lazy(() => import("../browser/BrowserCard").then((module) => ({ default: module.BrowserCard })));

export function WorkspaceCanvas(props: WorkspaceCanvasProps): React.JSX.Element {
  const {
    settings, backgroundsSuspended = false, mediaData, sessions, limits, limitsLoadState, plugins, browser,
    browserViewVisible, homeEditing, camera, onCameraChange, onGoHome,
    onOpenSettings, onOpenAgent, onOpenContainers, onOpenTerminal, onOpenBrowser, onOpenExplorer, onCancelHomeEdit, onOpenTerminalUrl, onFocusSession,
    activeSessionId, browserSelected, renamingSessionId, closeRequestedSessionId, fullscreenSessionId, onToggleFullscreen, onSelectSession,
    onSelectBrowser, onClearCanvasSelection, onRenameSession, onRenameEnd,
    onRequestMedia, onRemoveMedia, onHomeSettingsChange, onHomeLayoutChange, onHomeGridSizeChange,
    onFinishHomeEdit, onResetHomeLayout, onPluginError, onPluginCanvasBoundsChange,
    onDisposePluginCanvas, onFocusPluginCanvas, onSessionBoundsChange,
    onRestartSession, onDisposeSession, onBrowserBoundsChange, onFocusBrowser,
    onCloseBrowser, onCreateCanvasRegion, onChangeCanvasRegion,
    onCanvasRegionBoundsChange, onDeleteCanvasRegion, onCreateStickyNote,
    onStickyNoteBoundsChange, onStickyNoteTextChange, onDeleteStickyNote,
    fileCardState, onOpenFiles, onFocusFileCard, onFileCardBoundsChange,
    onCloseFileCard, onChooseFileFolder, onOpenFileDirectory, onOpenFile,
    onFileQuickOpen, onOpenLink, onNavigateFileFolder, onPlaceFile,
    materials, onAddMaterialFiles, onPickMaterials, onPasteMaterials, onMaterialBoundsChange,
    onMaterialBoundsChangeBatch, onRemoveMaterial, onMaterialCommand, remarks, handoffs, onAddRemark, onRemarkAction,
    onSendMaterialRemarks, onSendAllRemarks, surfacesMounted = true
  } = props;
  const viewport = useRef<HTMLDivElement>(null);
  const [fullscreenLayer, setFullscreenLayer] = useState<HTMLDivElement | null>(null);
  const [contextMenu, setContextMenu] = useState<CanvasMenuState | null>(null);
  const [regionEditor, setRegionEditor] = useState<RegionEditorState | null>(null);
  const [commandPaletteOpen, setCommandPaletteOpen] = useState(false);
  // Out of the startup bundle, preloaded once the canvas is idle, rendered without a Suspense boundary (see preloadedSurface).
  const CanvasContextMenu = usePreloadedSurface(canvasContextMenuSurface, contextMenu !== null);
  const CanvasCommandPalette = usePreloadedSurface(canvasCommandPaletteSurface, commandPaletteOpen);
  useEffect(() => preloadWhenIdle([canvasContextMenuSurface, canvasCommandPaletteSurface]), []);
  const [radialLauncher, setRadialLauncher] = useState<{
    anchor: Point;
    pointerAnchor: Point;
    canvasPosition: SessionLaunchPoint;
    pointerId: number;
  } | null>(null);
  const suppressNextContextMenu = useRef(false);
  const pendingRadialContextMenu = useRef<CanvasMenuState | null>(null);
  const [noteEditRequest, setNoteEditRequest] = useState<{ id: string; version: number } | null>(null);
  const [fileQuickOpenRequest, setFileQuickOpenRequest] = useState<{ id: string; version: number } | null>(null);
  const [materialRemoveRequest, setMaterialRemoveRequest] = useState<{ id: string; version: number } | null>(null);

  const [regionMovePreview, setRegionMovePreview] = useState<RegionMovePreview | null>(null);
  const [marqueeSelection, setMarqueeSelection] = useState<ReadonlySet<string>>(EMPTY_MARQUEE_SELECTION);
  // Auto-sort state lives in renderer memory only: the last criterion for this app session and
  // the single undo step. Nothing here is persisted.
  const [autoSortState, setAutoSortState] = useState(NO_AUTO_SORT);
  const [regionAutoSortStates, setRegionAutoSortStates] = useState<ReadonlyMap<string, CanvasAutoSortState>>(() => new Map());
  useEffect(() => {
    setRegionAutoSortStates((current) => {
      const next = new Map(current);
      pruneToLive(next, new Set(settings.canvasRegions.map((region) => region.id)));
      return next.size === current.size ? current : next;
    });
  }, [settings.canvasRegions]);
  // The windows the last sort or undo moved: they glide and keep an outline for a moment. Outline
  // only: unlike the marquee selection it never makes them a drag group or narrows the next sort.
  const [autoSortMarked, setAutoSortMarked] = useState<ReadonlySet<string>>(EMPTY_MARQUEE_SELECTION);
  const [masterPixelSkinSessionIds, setMasterPixelSkinSessionIds] = useState<ReadonlySet<string>>(() => new Set());
  const overlays = useRef<HTMLDivElement | null>(null);
  const [remarkPopover, setRemarkPopover] = useState<HTMLDivElement | null>(null);
  const [hudRoot, setHudRoot] = useState<HTMLDivElement | null>(null);
  const attachOverlays = useCallback((element: HTMLDivElement | null) => {
    overlays.current = element;
    setHudRoot(element);
  }, []);
  const lastPointerClient = useRef<Point | null>(null);
  const [overlayRects, setOverlayRects] = useState<SessionBounds[]>([]);
  const sessionsRef = useRef(sessions);
  sessionsRef.current = sessions;
  // The navigation hooks read the camera through a ref; this one always reads the store.
  const cameraRef = useMemo<MutableRefObject<CameraState>>(() => ({
    get current() { return camera.get(); },
    set current(next: CameraState) { camera.set(next); }
  }), [camera]);
  const commitCamera = useCallback((next: CameraState): void => {
    onCameraChange(next);
  }, [onCameraChange]);
  const scene = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    // The scene follows the camera without a React render: the transform is written straight to the DOM,
    // synchronously, before anything that measures the scene (the browser card) renders.
    let summaryScale = -1;
    const apply = (): void => {
      if (!scene.current) return;
      scene.current.style.transform = sceneTransform(camera.get());
      const nextScale = summaryScaleForZoom(camera.get().zoom);
      if (nextScale !== summaryScale) {
        summaryScale = nextScale;
        scene.current.style.setProperty("--terminal-summary-scale", String(nextScale));
      }
    };
    apply();
    return camera.subscribe(() => {
      apply();
      // What each terminal card covers on screen decides which ones draw with WebGL. The pool waits for the
      // camera to settle, so a pan only restarts its timer.
      webglContextPool().viewportChanged();
    });
  }, [camera]);
  useEffect(() => {
    webglContextPool().viewportChanged();
  }, [homeEditing, fullscreenSessionId]);

  const updateRegionMovePreview = useCallback((regionId: string, bounds: SessionBounds | null): void => {
    setRegionMovePreview((current) => {
      if (bounds === null) return current?.regionId === regionId ? null : current;
      if (current?.regionId === regionId) return { ...current, currentBounds: copyBounds(bounds) };
      const region = settings.canvasRegions.find((candidate) => candidate.id === regionId);
      if (!region) return null;
      const startRegion = { ...region, ...copyBounds(bounds) };
      return {
        regionId,
        startBounds: copyBounds(bounds),
        currentBounds: copyBounds(bounds),
        sessionBounds: containedBounds(sessions, startRegion),
        pluginBounds: containedBounds(settings.pluginCanvas, startRegion),
        browserBounds: settings.browserCanvas && boundsInsideRegion(settings.browserCanvas, startRegion)
          ? copyBounds(settings.browserCanvas)
          : null,
        noteBounds: containedBounds(settings.stickyNotes, startRegion),
        fileCardBounds: containedBounds(settings.fileCards, startRegion),
        materialBounds: containedBounds(materials, startRegion)
      };
    });
  }, [materials, sessions, settings.browserCanvas, settings.canvasRegions, settings.fileCards, settings.pluginCanvas, settings.stickyNotes]);


  // A press can lose its pointer (window blur, leaving Edit HOME) before it reaches a
  // pointer-up, so the scene drops any live preview instead of leaving it stuck.
  const clearRegionMovePreview = useCallback((): void => {
    setRegionMovePreview(null);
  }, []);

  useEffect(() => {
    window.addEventListener("blur", clearRegionMovePreview);
    return () => window.removeEventListener("blur", clearRegionMovePreview);
  }, [clearRegionMovePreview]);

  useEffect(() => {
    if (homeEditing) clearRegionMovePreview();
  }, [clearRegionMovePreview, homeEditing]);

  const previewDelta = regionMovePreview ? {
    x: regionMovePreview.currentBounds.position.x - regionMovePreview.startBounds.position.x,
    y: regionMovePreview.currentBounds.position.y - regionMovePreview.startBounds.position.y
  } : null;
  const renderedCanvasRegions = useMemo(() => settings.canvasRegions.map((region) => (
    regionMovePreview?.regionId === region.id
      ? { ...region, ...copyBounds(regionMovePreview.currentBounds) }
      : region
  )), [regionMovePreview, settings.canvasRegions]);
  const renderedSessions = useMemo(() => sessions.map((session) => {
    const start = regionMovePreview?.sessionBounds.get(session.id);
    return start && previewDelta ? { ...session, ...translateBounds(start, previewDelta) } : session;
  }), [previewDelta, regionMovePreview, sessions]);
  const renderedPluginCanvas = useMemo(() => settings.pluginCanvas.map((instance) => {
    const start = regionMovePreview?.pluginBounds.get(instance.id);
    return start && previewDelta ? { ...instance, ...translateBounds(start, previewDelta) } : instance;
  }), [previewDelta, regionMovePreview, settings.pluginCanvas]);
  const renderedBrowserCanvas = useMemo(() => (
    settings.browserCanvas && regionMovePreview?.browserBounds && previewDelta
      ? { ...settings.browserCanvas, ...translateBounds(regionMovePreview.browserBounds, previewDelta) }
      : settings.browserCanvas
  ), [previewDelta, regionMovePreview, settings.browserCanvas]);
  const renderedStickyNotes = useMemo(() => settings.stickyNotes.map((note) => {
    const start = regionMovePreview?.noteBounds.get(note.id);
    return start && previewDelta ? { ...note, ...translateBounds(start, previewDelta) } : note;
  }), [previewDelta, regionMovePreview, settings.stickyNotes]);
  const renderedFileCards = useMemo(() => settings.fileCards.map((card) => {
    const start = regionMovePreview?.fileCardBounds.get(card.id);
    return start && previewDelta ? { ...card, ...translateBounds(start, previewDelta) } : card;
  }), [previewDelta, regionMovePreview, settings.fileCards]);
  // The shortcut listener is subscribed once; this ref keeps the quick-open
  // hotkey mapped to the latest rendered cards without re-subscribing.
  const renderedFileCardsRef = useRef(renderedFileCards);
  renderedFileCardsRef.current = renderedFileCards;
  const { remarkDraft, selectedRemarkId, materialNames, remarkActions, remarkingFor } = useRemarkDraft({
    materials,
    remarks,
    onAddRemark,
    onRemarkAction,
    onSendMaterialRemarks
  });
  const renderedMaterials = useMemo(() => materials.map((material) => {
    const start = regionMovePreview?.materialBounds.get(material.id);
    return start && previewDelta ? { ...material, ...translateBounds(start, previewDelta) } : material;
  }), [materials, previewDelta, regionMovePreview]);


  const renderablePluginIds = useMemo(() => new Set(settings.pluginCanvas.filter((instance) => {
    const plugin = plugins.find((candidate) => candidate.manifest.id === instance.pluginId && candidate.enabled);
    return plugin?.manifest.contributions.some((candidate) => (
      candidate.id === instance.contributionId && candidate.kind === "canvas-app"
    ));
  }).map((instance) => instance.id)), [plugins, settings.pluginCanvas]);
  const minimapPluginCanvas = useMemo(
    () => renderedPluginCanvas.filter((instance) => renderablePluginIds.has(instance.id)),
    [renderedPluginCanvas, renderablePluginIds]
  );
  const activeLayerIds = useMemo(() => [
    ...renderedSessions.map((session) => terminalLayerId(session.id)),
    ...renderedPluginCanvas.filter((instance) => renderablePluginIds.has(instance.id)).map((instance) => pluginLayerId(instance.id)),
    ...(renderedBrowserCanvas ? [browserLayerId] : []),
    ...renderedStickyNotes.map((note) => noteLayerId(note.id)),
    ...renderedFileCards.map((card) => filesLayerId(card.id)),
    ...renderedMaterials.map((material) => materialLayerId(material.id))
  ], [renderablePluginIds, renderedBrowserCanvas, renderedFileCards, renderedMaterials, renderedPluginCanvas, renderedSessions, renderedStickyNotes]);

  const [layerOrder, setLayerOrder] = useState<string[]>(activeLayerIds);
  useEffect(() => {
    setLayerOrder((current) => reconcileCanvasLayerOrder(current, activeLayerIds));
  }, [activeLayerIds]);
  const raiseLayer = useCallback((id: string): void => {
    setLayerOrder((current) => bringCanvasLayerToFront(current, id));
  }, []);
  const boundsByLayer = useMemo(() => {
    const result = new Map<string, SessionBounds>();
    for (const session of renderedSessions) result.set(terminalLayerId(session.id), session);
    for (const instance of renderedPluginCanvas) {
      if (renderablePluginIds.has(instance.id)) result.set(pluginLayerId(instance.id), instance);
    }
    if (renderedBrowserCanvas) result.set(browserLayerId, renderedBrowserCanvas);
    for (const note of renderedStickyNotes) result.set(noteLayerId(note.id), note);
    for (const card of renderedFileCards) result.set(filesLayerId(card.id), card);
    for (const material of renderedMaterials) result.set(materialLayerId(material.id), material);
    return result;
  }, [renderablePluginIds, renderedBrowserCanvas, renderedFileCards, renderedMaterials, renderedPluginCanvas, renderedSessions, renderedStickyNotes]);

  const allWindowBounds = useMemo((): SessionBounds[] => [
    ...renderedSessions,
    ...renderedPluginCanvas.filter((instance) => renderablePluginIds.has(instance.id)),
    ...(renderedBrowserCanvas ? [renderedBrowserCanvas] : []),
    ...renderedStickyNotes,
    ...renderedFileCards,
    ...renderedMaterials
  ], [renderablePluginIds, renderedBrowserCanvas, renderedFileCards, renderedMaterials, renderedPluginCanvas, renderedSessions, renderedStickyNotes]);

  const focusCandidates: CanvasFocusCandidate[] = [
    ...renderedSessions.map((session) => ({ id: terminalCanvasWidgetId(session.id), bounds: session })),
    ...renderedPluginCanvas
      .filter((instance) => renderablePluginIds.has(instance.id))
      .map((instance) => ({ id: pluginCanvasWidgetId(instance.id), bounds: instance })),
    ...(renderedBrowserCanvas ? [{ id: browserCanvasWidgetId, bounds: renderedBrowserCanvas }] : []),
    ...renderedFileCards.map((card) => ({ id: filesCanvasWidgetId(card.id), bounds: card }))
  ];

  const homeBounds = useMemo((): SessionBounds => ({
    position: { x: 0, y: 0 },
    size: homeGridPixelSize(settings.homeGridSize)
  }), [settings.homeGridSize]);
  // Snap targets are built only for the card whose drag or resize starts, from the layout of that moment.
  const snapLayout = useRef<SnapLayout>({ fixed: [], windows: [], byLayer: new Map() });
  snapLayout.current = {
    get fixed() {
      return [homeBounds, ...renderedCanvasRegions.map((candidate) => ({ position: candidate.position, size: candidate.size }))];
    },
    windows: allWindowBounds,
    byLayer: boundsByLayer
  };
  const [snapTargets] = useState(() => snapTargetGetters(() => snapLayout.current));
  useEffect(() => {
    snapTargets.prune(new Set(boundsByLayer.keys()));
  }, [boundsByLayer, snapTargets]);

  const selectMarquee = useCallback((bounds: SessionBounds | null): void => {
    if (bounds === null) {
      setMarqueeSelection(EMPTY_MARQUEE_SELECTION);
      return;
    }
    // Every rendered layer, not just terminals: the selection holds `data-canvas-layer-id` values.
    const ids = [...boundsByLayer]
      .filter(([, layerBounds]) => boundsIntersect(bounds, layerBounds))
      .map(([layerId]) => layerId);
    // Presentation-only: the marquee never moves logical input focus or the active
    // session, and a group drag is read from the selection alone.
    setMarqueeSelection(ids.length === 0 ? EMPTY_MARQUEE_SELECTION : new Set(ids));
  }, [boundsByLayer]);

  const groupDragBasis = useRef<GroupDragBasis | null>(null);

  /** Persist new bounds for several layers, each by its own kind; materials go in one batch. */
  const commitLayerBounds = useCallback((next: ReadonlyMap<string, SessionBounds>): void => {
    const materialBatch: { id: string; bounds: SessionBounds }[] = [];
    for (const [layerId, moved] of next) {
      const ref = parseCanvasLayerId(layerId);
      if (!ref) continue;
      // Commit each window by its own identity, including individual Browser cards.
      if (ref.kind === "terminal" && ref.targetId !== null) onSessionBoundsChange(ref.targetId, moved);
      else if (ref.kind === "plugin" && ref.targetId !== null) onPluginCanvasBoundsChange(ref.targetId, moved);
      else if (ref.kind === "note" && ref.targetId !== null) onStickyNoteBoundsChange(ref.targetId, moved);
      else if (ref.kind === "files" && ref.targetId !== null) onFileCardBoundsChange(ref.targetId, moved);
      else if (ref.kind === "material" && ref.targetId !== null) materialBatch.push({ id: ref.targetId, bounds: moved });
      else if (ref.kind === "browser" && settings.browserCanvas) onBrowserBoundsChange({ ...settings.browserCanvas, ...moved });
    }
    if (materialBatch.length > 0) onMaterialBoundsChangeBatch(materialBatch);
  }, [onBrowserBoundsChange, onFileCardBoundsChange, onMaterialBoundsChangeBatch, onPluginCanvasBoundsChange,
    onSessionBoundsChange, onStickyNoteBoundsChange, settings.browserCanvas]);

  // The outline of a sort clears after a moment, or at the next press anywhere on the canvas.
  useEffect(() => {
    if (autoSortMarked.size === 0) return;
    const clear = (): void => setAutoSortMarked(EMPTY_MARQUEE_SELECTION);
    const timer = window.setTimeout(clear, AUTO_SORT_MARK_MS);
    const element = viewport.current;
    element?.addEventListener("pointerdown", clear, true);
    return () => {
      window.clearTimeout(timer);
      element?.removeEventListener("pointerdown", clear, true);
    };
  }, [autoSortMarked]);

  const beginGroupDrag = useCallback((layerId: string): void => {
    const anchor = boundsByLayer.get(layerId);
    if (!anchor) return;
    // Frozen here, once: the preview moves the rendered bounds, so the commit must not
    // read them back, and a layer that appears mid-gesture is not part of this drag.
    const members = new Map<string, SessionBounds>();
    for (const memberLayerId of [layerId, ...marqueeSelection]) {
      const memberBounds = boundsByLayer.get(memberLayerId);
      if (memberBounds) members.set(memberLayerId, memberBounds);
    }
    groupDragBasis.current = { layerId, anchor, members };
  }, [boundsByLayer, marqueeSelection]);

  const commitGroupDrag = useCallback((layerId: string, delta: Point): void => {
    const basis = groupDragBasis.current;
    groupDragBasis.current = null;
    if (!basis || basis.layerId !== layerId) return;
    const { anchor, members } = basis;
    // The pressed card is the only one that snaps: one `snapMove` call yields a rigid
    // world delta applied to every member, so relative offsets survive. Members are
    // excluded from the targets, otherwise a card would snap onto its own neighbours.
    const targets = [
      homeBounds,
      ...renderedCanvasRegions.map((candidate) => ({ position: candidate.position, size: candidate.size })),
      ...[...boundsByLayer]
        .filter(([candidateLayerId]) => !members.has(candidateLayerId))
        .map(([, candidateBounds]) => candidateBounds)
    ];
    const movedAnchor = translateBounds(anchor, delta);
    const anchorPosition = settings.snapToGrid
      ? snapMove(movedAnchor.position, anchor.size, targets)
      : movedAnchor.position;
    const rigid = {
      x: anchorPosition.x - anchor.position.x,
      y: anchorPosition.y - anchor.position.y
    };
    commitLayerBounds(new Map([...members].map(([memberLayerId, memberBounds]) => [
      memberLayerId,
      translateBounds(memberBounds, rigid)
    ])));
  }, [boundsByLayer, commitLayerBounds, homeBounds, renderedCanvasRegions, settings.snapToGrid]);

  const focusController = useCanvasWidgetFocus({
    viewport,
    settings,
    activeSessionId,
    browserSelected,
    widgetTreeVersion: [
      browserViewVisible ? "browser-visible" : "browser-hidden",
      renderedBrowserCanvas ? "browser-card" : "no-browser-card",
      sessions.map((session) => session.id).join(","),
      plugins.map((plugin) => [
        plugin.manifest.id,
        plugin.enabled ? "enabled" : "disabled",
        plugin.manifest.contributions.map((contribution) => contribution.id).join(",")
      ].join(":")).join(";"),
      settings.pluginCanvas.map((instance) => instance.id).join(","),
      settings.stickyNotes.map((note) => note.id).join(","),
      settings.fileCards.map((card) => card.id).join(","),
      materials.map((material) => material.id).join(","),

      settings.homeLayout.map((placement) => placement.widgetId).join(",")
    ].join("|")
  });
  // One owner for "bring this session to the front": HOME rows, attention and chat history
  // must both raise the card's layer, focus it, and apply the layer raise through onFocusSession.
  const focusSessionFromHome = useCallback((session: SessionSnapshot): void => {
    returnHudFocusToCanvas();
    raiseLayer(terminalLayerId(session.id));
    focusController.focus(terminalCanvasWidgetId(session.id), "explicit");
    onFocusSession(session);
  }, [focusController, onFocusSession, raiseLayer]);
  const attention = useMemo(() => attentionSessions(renderedSessions), [renderedSessions]);
  // Linux desktop embeds also need the bounds of the DOM overlays above them.
  useEffect(() => {
    const root = overlays.current;
    if (!root) return;
    const slots = [...root.querySelectorAll<HTMLElement>(".canvas-overlay-slot")];
    const measure = (): void => {
      const rootRect = root.getBoundingClientRect();
      const next = slots.map((slot) => {
        const rect = slot.getBoundingClientRect();
        return {
          position: { x: rect.left - rootRect.left, y: rect.top - rootRect.top },
          size: { width: rect.width, height: rect.height }
        };
      });
      // Compared by value: a re-render that leaves the layout alone must not publish new state,
      // otherwise the observer and the state update could ping-pong forever.
      setOverlayRects((current) => (
        next.length === current.length && next.every((rect, index) => boundsEqual(rect, current[index]))
          ? current
          : next
      ));
    };
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(root);
    for (const slot of slots) observer.observe(slot);
    return () => observer.disconnect();
  }, [
    attention.length,
    settings.attentionQueuePlacement,
    settings.attentionQueueVisible,
    settings.agentChatHistoryVisible,
    settings.agentChatHistoryPlacement,
    settings.canvasControlsPlacement,
    settings.minimapPlacement,
    settings.shortcutHintsPlacement,
    settings.showShortcutHints,
    settings.uiScale,
    remarkDraft?.picking
  ]);
  const higherBrowserLayers = useMemo(() => canvasLayersAbove(layerOrder, browserLayerId), [layerOrder]);
  const selectedRemark = selectedRemarkId ? remarks.find((remark) => remark.id === selectedRemarkId) ?? null : null;
  const popoverMaterial = remarkDraft
    ? renderedMaterials.find((material) => material.id === remarkDraft.materialId) ?? null
    : selectedRemark
      ? renderedMaterials.find((material) => material.id === selectedRemark.target.materialId) ?? null
      : null;
  const popoverRect = useRemarkPopoverRect(
    camera,
    !homeEditing && !remarkDraft?.picking ? popoverMaterial : null,
    viewport,
    settings.uiScale
  );
  const browserPreviewAllowed = browserViewVisible && fullscreenSessionId === null && !homeEditing;
  const nativeContentVisible = browserPreviewAllowed
    && contextMenu === null && regionEditor === null && !commandPaletteOpen && radialLauncher === null;
  const wheelNavigation = useCanvasWheelNavigation({
    viewport,
    settings,
    cameraRef,
    widgetFocusRef: focusController.stateRef,
    commitCamera
  });
  const { hudSnapshotRects, onBrowserHudChange } = props;
  const nativeHudEnabled = nativeContentVisible && surfacesMounted && renderedBrowserCanvas !== null;
  const { routeWidgetWheelToCanvas, applyCanvasWheel } = wheelNavigation;
  useLayoutEffect(() => {
    if (!hudRoot) return;
    onBrowserHudChange({ root: hudRoot, enabled: nativeHudEnabled, remarkPopover, reservedWheel: routeWidgetWheelToCanvas, applyCanvasWheel });
    return () => onBrowserHudChange(null);
  }, [hudRoot, nativeHudEnabled, remarkPopover, routeWidgetWheelToCanvas, applyCanvasWheel, onBrowserHudChange]);
  const pointerNavigation = useCanvasPointerNavigation({
    viewport,
    settings,
    cameraRef,
    canvasOverrideActiveRef: wheelNavigation.canvasOverrideActiveRef,
    commitCamera,
    selectedLayerIds: marqueeSelection,
    onMarqueeSelection: selectMarquee,
    onGroupDragStart: beginGroupDrag,
    onGroupDrag: commitGroupDrag
  });
  // Live preview of a travelled group drag: every selected layer of every kind moves together.
  const withGroupNudge = <T extends SessionBounds>(layerId: string, item: T): T => (
    marqueeSelection.has(layerId) && pointerNavigation.groupNudge
      ? { ...item, ...translateBounds(item, pointerNavigation.groupNudge) }
      : item
  );
  const widgetFocus = focusController.state;
  // TerminalCard is memoized: its callbacks are the same functions on every render and call the latest
  // handlers through this ref, so a pan (a workspace render per pointer move) renders no card.
  const terminalCardHandlers = useRef<TerminalCardHandlers | null>(null);
  terminalCardHandlers.current = {
    activate(selectedSession, fullscreen) {
      if (!fullscreen) raiseLayer(terminalLayerId(selectedSession.id));
      focusController.focus(terminalCanvasWidgetId(selectedSession.id), "explicit");
      onFocusSession(selectedSession);
    },
    select(id, fullscreen) {
      if (!fullscreen) raiseLayer(terminalLayerId(id));
      focusController.cancelHover();
      focusController.focus(terminalCanvasWidgetId(id), "explicit");
      onSelectSession(id);
    },
    toggleFullscreen: onToggleFullscreen,
    rename: onRenameSession,
    renameEnd: onRenameEnd,
    boundsChange: onSessionBoundsChange,
    restart: onRestartSession,
    dispose: onDisposeSession,
    openUrl: onOpenTerminalUrl
  };
  const terminalCardCallbacks = useMemo(() => {
    const latest = terminalCardHandlers;
    const shared = {
      onRename: (id: string, title: string) => latest.current!.rename(id, title),
      onRenameEnd: () => latest.current!.renameEnd(),
      onRestart: (id: string, resume?: boolean) => latest.current!.restart(id, resume),
      onDispose: (id: string, keepEnvironmentData?: boolean) => latest.current!.dispose(id, keepEnvironmentData),
      onOpenUrl: (url: string) => latest.current!.openUrl(url)
    };
    return {
      canvas: {
        ...shared,
        onActivate: (selectedSession: SessionSnapshot) => latest.current!.activate(selectedSession, false),
        onSelect: (id: string) => latest.current!.select(id, false),
        onBoundsChange: (id: string, bounds: SessionBounds) => latest.current!.boundsChange(id, bounds)
      },
      fullscreen: {
        ...shared,
        onActivate: (selectedSession: SessionSnapshot) => latest.current!.activate(selectedSession, true),
        onSelect: (id: string) => latest.current!.select(id, true),
        onBoundsChange: () => {}
      }
    };
  }, []);
  const fullscreenToggles = useRef(new Map<string, () => void>());
  const toggleFullscreenFor = (id: string): (() => void) => {
    let toggle = fullscreenToggles.current.get(id);
    if (!toggle) {
      toggle = () => terminalCardHandlers.current!.toggleFullscreen(id);
      fullscreenToggles.current.set(id, toggle);
    }
    return toggle;
  };
  // Closed sessions leave nothing behind in per-session state.
  const liveSessionIds = useMemo(() => new Set(sessions.map((session) => session.id)), [sessions]);
  useEffect(() => {
    pruneToLive(fullscreenToggles.current, liveSessionIds);
    setMasterPixelSkinSessionIds((current) => keepLiveIds(current, liveSessionIds));
  }, [liveSessionIds]);
  const canvasOverrideActive = wheelNavigation.canvasOverrideActive;
  const homeLayoutValid = homeLayoutFitsGrid(settings.homeLayout, settings.homeGridSize);
  const editedRegion = regionEditor?.mode === "edit"
    ? settings.canvasRegions.find((region) => region.id === regionEditor.regionId) ?? null
    : null;
  const contextRegion = contextMenu?.kind === "region"
    ? settings.canvasRegions.find((region) => region.id === contextMenu.targetId) ?? null
    : null;
  const menuLaunchPoint = contextMenu && contextRegion
    ? { ...contextMenu.worldPoint, regionId: contextRegion.id }
    : contextMenu?.worldPoint;

  const viewportPoint = useCallback((clientX: number, clientY: number): Point => {
    const bounds = viewport.current?.getBoundingClientRect();
    return { x: clientX - (bounds?.left ?? 0), y: clientY - (bounds?.top ?? 0) };
  }, []);
  const menuPosition = useCallback((clientX: number, clientY: number): Point => {
    const bounds = viewport.current?.getBoundingClientRect();
    if (!bounds) return { x: 12, y: 12 };
    return clampCanvasMenuPosition(
      viewportPoint(clientX, clientY),
      { width: bounds.width, height: bounds.height },
      { width: 300 * settings.uiScale, height: 420 * settings.uiScale }
    );
  }, [settings.uiScale, viewportPoint]);
  const worldPoint = useCallback((clientX: number, clientY: number): Point => {
    const point = viewportPoint(clientX, clientY);
    const current = camera.get();
    return {
      x: (point.x - current.x) / current.zoom,
      y: (point.y - current.y) / current.zoom
    };
  }, [camera, viewportPoint]);
  const viewportCenterWorldPoint = useCallback((): Point => {
    const bounds = viewport.current?.getBoundingClientRect();
    const current = camera.get();
    return {
      x: ((bounds?.width ?? 1) / 2 - current.x) / current.zoom,
      y: ((bounds?.height ?? 1) / 2 - current.y) / current.zoom
    };
  }, [camera]);
  const centerMenuPosition = useCallback((): Point => {
    const bounds = viewport.current?.getBoundingClientRect();
    return {
      x: Math.max(12, (bounds?.width ?? 320) / 2 - 150 * settings.uiScale),
      y: Math.max(12, (bounds?.height ?? 420) / 2 - 120 * settings.uiScale)
    };
  }, [settings.uiScale]);
  const createNote = useCallback((point: Point): void => {
    const note = stickyNoteAtPoint(point, crypto.randomUUID());
    onCreateStickyNote(note);
    setNoteEditRequest((current) => ({ id: note.id, version: (current?.version ?? 0) + 1 }));
    setContextMenu(null);
    setCommandPaletteOpen(false);
  }, [onCreateStickyNote]);
  const pickMaterialsAt = useCallback((point: Point): void => {
    onPickMaterials(point);
    setContextMenu(null);
    setCommandPaletteOpen(false);
  }, [onPickMaterials]);
  const pasteMaterialsAt = useCallback((point: Point): void => {
    onPasteMaterials(point);
    setContextMenu(null);
    setCommandPaletteOpen(false);
  }, [onPasteMaterials]);
  const pastePoint = useCallback((): Point => {
    const pointer = lastPointerClient.current;
    const bounds = viewport.current?.getBoundingClientRect();
    return pointer && bounds && pointer.x >= bounds.left && pointer.x <= bounds.right
      && pointer.y >= bounds.top && pointer.y <= bounds.bottom
      ? worldPoint(pointer.x, pointer.y)
      : viewportCenterWorldPoint();
  }, [viewportCenterWorldPoint, worldPoint]);
  const openMaterialMenu = useCallback((id: string, client: Point): void => {
    setRegionEditor(null);
    setCommandPaletteOpen(false);
    setContextMenu({
      kind: "material",
      position: menuPosition(client.x, client.y),
      worldPoint: worldPoint(client.x, client.y),
      targetId: id
    });
  }, [menuPosition, worldPoint]);
  const launchAt = useCallback((provider: ProviderId, point?: SessionLaunchPoint): void => {
    if (provider === "terminal") onOpenTerminal(point);
    else onOpenAgent(provider, point);
    setContextMenu(null);
    setCommandPaletteOpen(false);
  }, [onOpenAgent, onOpenTerminal]);

  const activateRadialItem = useCallback((item: RadialLauncherItemId, fromPointerRelease = false): void => {
    const launcher = radialLauncher;
    if (!launcher) return;
    suppressNextContextMenu.current = fromPointerRelease;
    if (fromPointerRelease) {
      window.setTimeout(() => {
        suppressNextContextMenu.current = false;
      }, 0);
    }
    pendingRadialContextMenu.current = null;
    setRadialLauncher(null);
    if (item === "note") createNote(launcher.canvasPosition);
    else if (item === "browser") onOpenBrowser(launcher.canvasPosition);
    else if (item === "settings") onOpenSettings();
    else launchAt(item, launcher.canvasPosition);
  }, [createNote, launchAt, onOpenBrowser, onOpenSettings, radialLauncher]);

  const closeRadialLauncher = useCallback((reason: "release" | "cancel" = "cancel"): void => {
    setRadialLauncher(null);
    if (reason === "release" && pendingRadialContextMenu.current) {
      setContextMenu(pendingRadialContextMenu.current);
    }
    pendingRadialContextMenu.current = null;
  }, []);

  const openRadialLauncher = useCallback((event: React.PointerEvent<HTMLDivElement>): boolean => {
    if (!settings.radialLauncherEnabled || event.button !== 2 || shouldKeepCanvasContextMenu(event.target)) return false;
    const anchor = viewportPoint(event.clientX, event.clientY);
    const point = worldPoint(event.clientX, event.clientY);
    const regionId = event.target instanceof Element
      ? event.target.closest<HTMLElement>("[data-canvas-region-id]")?.dataset.canvasRegionId : undefined;
    // The radial overlay may receive the contextmenu event before a stationary release.
    pendingRadialContextMenu.current = regionId
      ? { kind: "region", targetId: regionId, position: menuPosition(event.clientX, event.clientY), worldPoint: point }
      : null;
    setContextMenu(null);
    setRegionEditor(null);
    setCommandPaletteOpen(false);
    setRadialLauncher({
      anchor,
      pointerAnchor: { x: event.clientX, y: event.clientY },
      canvasPosition: regionId ? { ...point, regionId } : point,
      pointerId: event.pointerId
    });
    event.stopPropagation();
    return true;
  }, [menuPosition, settings.radialLauncherEnabled, viewportPoint, worldPoint]);

  useEffect(() => {
    if (!settings.radialLauncherEnabled) closeRadialLauncher();
  }, [closeRadialLauncher, settings.radialLauncherEnabled]);

  const canvasViewportSize = useCallback((): Size => {
    const bounds = viewport.current?.getBoundingClientRect();
    return { width: bounds?.width ?? 1360, height: bounds?.height ?? 820 };
  }, []);

  /** Frames the HOME zone and every window; an empty canvas just goes HOME. */
  const fitCanvas = useCallback((): void => {
    const fitted = cameraFittingContent([homeBounds, ...allWindowBounds], canvasViewportSize());
    if (fitted === null) {
      onGoHome();
      return;
    }
    commitCamera(fitted);
  }, [allWindowBounds, canvasViewportSize, commitCamera, homeBounds, onGoHome]);

  const focusDirection = useCallback((direction: CanvasFocusDirection): void => {
    const target = canvasWidgetInDirection(
      focusCandidates,
      focusController.state.id,
      direction,
      viewportCenterWorldPoint()
    );
    if (target === null) return;
    const session = renderedSessions.find((candidate) => terminalCanvasWidgetId(candidate.id) === target);
    if (session) {
      focusSessionFromHome(session);
      return;
    }
    returnHudFocusToCanvas();
    const instance = renderedPluginCanvas.find((candidate) => pluginCanvasWidgetId(candidate.id) === target);
    if (instance) {
      raiseLayer(pluginLayerId(instance.id));
      focusController.focus(target, "explicit");
      onFocusPluginCanvas(instance.id);
      return;
    }
    if (renderedBrowserCanvas && target === browserCanvasWidgetId) {
      raiseLayer(browserLayerId);
      focusController.focus(target, "explicit");
      onFocusBrowser();
      return;
    }
    const fileCard = renderedFileCards.find((candidate) => filesCanvasWidgetId(candidate.id) === target);
    if (fileCard) {
      raiseLayer(filesLayerId(fileCard.id));
      focusController.focus(target, "explicit");
      onFocusFileCard(fileCard.id);
    }
  }, [focusCandidates, focusController, focusSessionFromHome, onFocusBrowser, onFocusFileCard, onFocusPluginCanvas,
    renderedBrowserCanvas, renderedFileCards, renderedPluginCanvas, renderedSessions, raiseLayer, viewportCenterWorldPoint]);

  const fitCanvasRef = useRef(fitCanvas);
  fitCanvasRef.current = fitCanvas;
  const pasteMaterialsRef = useRef(() => onPasteMaterials(pastePoint()));
  pasteMaterialsRef.current = () => onPasteMaterials(pastePoint());
  const focusDirectionRef = useRef(focusDirection);
  focusDirectionRef.current = focusDirection;

  useEffect(() => {
    if (homeEditing || !browserViewVisible) {
      setContextMenu(null);
      setRegionEditor(null);
      setCommandPaletteOpen(false);
      setRadialLauncher(null);
      return;
    }
    const handleShortcut = (event: KeyboardEvent): void => {
      if (activeSessionId !== null
        && (isPixelSkinThemeId(settings.terminalBorderSkin) || isPixelSkinPackId(settings.terminalBorderSkin))
        && shouldTogglePixelSkinMasterView(
          event,
          sessionsRef.current.some((session) => session.id === activeSessionId),
          [settings.shortcuts.home, settings.shortcuts.renameWindow], settings.shortcuts.toggleDetail
        )
        && !isShortcutCaptureTarget(event.target)
        && !isRenameInputTarget(event.target)) {
        event.preventDefault();
        event.stopPropagation();
        setMasterPixelSkinSessionIds((current) => {
          const next = new Set(current);
          if (next.has(activeSessionId)) next.delete(activeSessionId);
          else next.add(activeSessionId);
          return next;
        });
        return;
      }
      if (shouldKeepNativeKeyboardInput(event.target, window.canvasTTY.window.isMacOS, event)) return;
      const focusAction = (Object.keys(CANVAS_FOCUS_ARROWS) as Array<"focusUp" | "focusDown" | "focusLeft" | "focusRight">)
        .find((action) => matchesShortcut(event, settings.shortcuts[action]));
      const direction = focusAction ? CANVAS_FOCUS_ARROWS[focusAction] : undefined;
      if (direction && !event.repeat
        && !isShortcutCaptureTarget(event.target) && !isRenameInputTarget(event.target)) {
        event.preventDefault();
        event.stopPropagation();
        focusDirectionRef.current(direction);
        return;
      }
      if (isShortcutCaptureTarget(event.target) || isRenameInputTarget(event.target) || event.repeat) return;
      if (matchesShortcut(event, settings.shortcuts.commandPalette)) {
        event.preventDefault();
        setContextMenu(null);
        setRegionEditor(null);
        setCommandPaletteOpen((current) => !current);
      } else if (matchesShortcut(event, settings.shortcuts.openSettings)) {
        event.preventDefault();
        setContextMenu(null);
        setRegionEditor(null);
        setCommandPaletteOpen(false);
        onOpenSettings();
      } else if ((event.metaKey || event.ctrlKey) && !event.altKey
        && matchesPhysicalOrLayoutKey(event, "KeyP", "p")) {
        // Quick open belongs to the focused Files card: focus its search input
        // and let its own input drive `files:search` through the App.
        const focusedId = focusController.stateRef.current.id;
        const activeCard = renderedFileCardsRef.current.find((card) => (
          filesCanvasWidgetId(card.id) === focusedId
        ));
        if (!activeCard) return;
        event.preventDefault();
        setContextMenu(null);
        setRegionEditor(null);
        setCommandPaletteOpen(false);
        setFileQuickOpenRequest((current) => ({
          id: activeCard.id,
          version: (current?.version ?? 0) + 1
        }));
      } else if ((event.ctrlKey || event.metaKey) && !event.altKey && matchesPhysicalOrLayoutKey(event, "KeyV", "v") && !event.shiftKey && !acceptsTextInput(event.target)) {
        event.preventDefault();
        pasteMaterialsRef.current();

      }
    };
    return bindHudInputWindows((target) => {
      target.addEventListener("keydown", handleShortcut, true);
      return () => {
        if (!target.closed) target.removeEventListener("keydown", handleShortcut, true);
      };
    });
  }, [activeSessionId, browserViewVisible, homeEditing, onOpenSettings,
    settings.shortcuts, settings.terminalBorderSkin]);

  const themeBackground = (BUNDLED_CANVAS_BACKGROUND_IDS as readonly string[]).includes(settings.canvasBackground)
    ? settings.canvasBackground : undefined;
  const backgroundPack = usePixelSkinPackAsset(
    isPixelSkinPackId(settings.canvasBackground) ? settings.canvasBackground : null, "background"
  );
  const packBackground = backgroundPack?.url;
  const backgroundMedia = backgroundPack?.media;

  const getTerminalBackground = (sessionId: string) => {
    const o = settings.terminalBackgroundOverrides[sessionId];
    return {
      background: o?.terminalBackground ?? settings.terminalBackground,
      transparentSurface: transparencyFor(settings.windowTransparency, "terminal") > 0,
      backgroundBrightness: o?.terminalBackgroundBrightness ?? settings.terminalBackgroundBrightness,
      backgroundContrast: o?.terminalBackgroundContrast ?? settings.terminalBackgroundContrast,
      backgroundSaturation: o?.terminalBackgroundSaturation ?? settings.terminalBackgroundSaturation,
      backgroundPaused: (o?.terminalBackgroundPaused ?? settings.terminalBackgroundPaused)
        || (settings.terminalBackgroundPauseInactive && activeSessionId !== sessionId),
      backgroundSpeed: o?.terminalBackgroundSpeed ?? settings.terminalBackgroundSpeed,
      backgroundScale: o?.terminalBackgroundScale ?? settings.terminalBackgroundScale,
      backgroundOffsetX: o?.terminalBackgroundOffsetX ?? settings.terminalBackgroundOffsetX,
      backgroundOffsetY: o?.terminalBackgroundOffsetY ?? settings.terminalBackgroundOffsetY,
      backgroundReadability: o?.terminalBackgroundReadability ?? settings.terminalBackgroundReadability,
      backgroundReadabilityStrength: o?.terminalBackgroundReadabilityStrength ?? settings.terminalBackgroundReadabilityStrength,
      backgroundPauseOnOutput: o?.terminalBackgroundPauseOnOutput ?? settings.terminalBackgroundPauseOnOutput,
      backgroundFocusDimming: o?.terminalBackgroundFocusDimming ?? settings.terminalBackgroundFocusDimming,
      backgroundSynchronized: settings.terminalBackgroundSynchronized,
    };
  };

  const renderTerminalCard = (session: SessionSnapshot, fullscreen: boolean): React.JSX.Element => (
    <TerminalCard
      key={session.id}
      terminalRuntime={props.terminalRuntime}
      session={withGroupNudge(terminalLayerId(session.id), session)}
      claudeCodeMcpEnabled={settings.claudeCodeMcpEnabled}
      grokAcpEnabled={settings.grokAcpEnabled}
      kimiAcpEnabled={settings.kimiAcpEnabled}
      shortcuts={settings.shortcuts}
      locale={settings.locale}
      palette={settings.palette}
      borderSkin={settings.terminalBorderSkin}
      {...getTerminalBackground(session.id)}
      backgroundsSuspended={backgroundsSuspended}
      skinDetail={settings.terminalSkinDetail}
      camera={fullscreen ? FULLSCREEN_CAMERA : camera}
      stackIndex={fullscreen ? 9999 : canvasLayerZIndex(layerOrder, terminalLayerId(session.id))}
      snapEnabled={!fullscreen && settings.snapToGrid}
      focusActivation={settings.focusActivation}
      invertTerminalWheel={settings.invertTerminalWheel}
      copyOnSelect={settings.copyOnSelect}
      terminalEngine={settings.terminalEngine}
      terminalPadding={settings.terminalPadding ?? "comfortable"}
      terminalPaddingPx={settings.terminalPaddingPx ?? 16}
      onChangeTerminalPadding={onHomeSettingsChange}
      captureCanvasWheelOverWidgets={!fullscreen && (routeWidgetWheelToCanvas || widgetFocus.id !== terminalCanvasWidgetId(session.id))}
      focused={widgetFocus.id === terminalCanvasWidgetId(session.id)}
      focusChangeSource={widgetFocus.source}
      focusRevision={widgetFocus.id === terminalCanvasWidgetId(session.id) ? widgetFocus.revision : 0}
      selected={activeSessionId === session.id}
      forceMasterDetail={fullscreen || masterPixelSkinSessionIds.has(session.id)}
      groupSelected={!fullscreen && (marqueeSelection.has(terminalLayerId(session.id)) || autoSortMarked.has(terminalLayerId(session.id)))}
      renaming={renamingSessionId === session.id}
      closeRequested={closeRequestedSessionId === session.id}
      onCloseRequestHandled={props.onCloseRequestHandled}
      fullscreen={fullscreen}
      hidden={!fullscreen && homeEditing}
      onToggleFullscreen={toggleFullscreenFor(session.id)}
      getSnapTargets={fullscreen ? NO_SNAP_TARGETS : snapTargets.forLayer(terminalLayerId(session.id))}
      {...(fullscreen ? terminalCardCallbacks.fullscreen : terminalCardCallbacks.canvas)}
      restoreEnabled={settings.sessionRestoreMode !== "off"}
    />
  );

  const hudPanels: { id: BrowserCanvasHudPanelId; placement: CanvasOverlayPlacement | "top-center" | null; content: React.JSX.Element }[] = [
    {
      id: "remark-reference",
      placement: remarkDraft?.picking ? "top-center" : null,
      content: (
        <div className="material-reference-banner" role="status" data-interactive="true">
          <UiIcon name="crosshair" size={16} />
          <span>{t(settings.locale, "remarkPickBanner")}</span>
          <button type="button" onClick={remarkActions.clearReference}>{t(settings.locale, "cancel")}</button>
        </div>
      )
    },
    {
      id: "agent-chat-history",
      placement: settings.agentChatHistoryVisible ? settings.agentChatHistoryPlacement : null,
      content: (
        <AgentChatHistoryHud settings={settings} sessions={sessions} onFocusSession={focusSessionFromHome}
          onOpenSettings={() => onOpenSettings({ section: "appearance", subtab: "interface", label: "agentChatHistoryPlacement" })}
          onResume={async (item) => {
            const session = await props.onResumeHistory(item, viewportCenterWorldPoint());
            focusSessionFromHome(session);
          }} />
      )
    },
    {
      id: "attention-queue",
      placement: attentionQueuePlacement(settings, attention.length),
      content: (
        <section className="attention-queue" aria-label={t(settings.locale, "needsAttention")}
          title={t(settings.locale, "needsAttentionHint")}>
          <span className="attention-queue__title">{t(settings.locale, "needsAttention")}</span>
          <span className="attention-queue__caption">{t(settings.locale, "needsAttentionCaption")}</span>
          {attention.map((session) => {
            const failureDetails = sessionFailureDetails(session, settings.locale);
            return (
              <div style={{ position: "relative" }} key={session.id}>
                <button
                  className="attention-queue__item"
                  data-session-tone={sessionStatusTone(session.status)}
                  type="button"
                  title={failureDetails ? undefined : session.title}
                  onClick={() => focusSessionFromHome(session)}
                >
                  <span>{session.title}</span>
                  <span>{sessionStatusLabel(settings.locale, session.status, session.provider)}</span>
                </button>
                {failureDetails && <SessionFailureDetails details={failureDetails} locale={settings.locale} />}
              </div>
            );
          })}
        </section>
      )
    },
    {
      id: "minimap",
      placement: settings.minimapPlacement,
      content: (
        <CanvasMinimap viewport={viewport} camera={camera} homeBounds={homeBounds}
        canvasRegions={renderedCanvasRegions} sessions={renderedSessions} stickyNotes={renderedStickyNotes}
        pluginCanvas={minimapPluginCanvas} fileCards={renderedFileCards}
        materials={renderedMaterials}
        browserCanvas={renderedBrowserCanvas} layerOrder={layerOrder}
        locale={settings.locale} interactionMode={settings.minimapInteractionMode}
        onCameraChange={commitCamera} />
      )
    },
    {
      id: "controls",
      placement: settings.canvasControlsPlacement,
      content: (
        <div className="canvas-controls" data-interactive="true">
          <button type="button" onClick={onGoHome} aria-label={t(settings.locale, "home")} title={t(settings.locale, "home")}><UiIcon name="home" size={17} /></button>
          <button type="button" onClick={fitCanvas} title={t(settings.locale, "fitCanvas")} aria-label={t(settings.locale, "fitCanvas")}><UiIcon name="maximize" size={17} /></button>
          <button type="button" onClick={() => wheelNavigation.zoomBy(0.82)} title={t(settings.locale, "zoomOut")}><UiIcon name="zoom-out" size={17} /></button>
          <button type="button" onClick={() => wheelNavigation.zoomBy(1.22)} title={t(settings.locale, "zoomIn")}><UiIcon name="zoom-in" size={17} /></button>
        </div>
      )
    },
    {
      id: "shortcut-hints",
      placement: settings.showShortcutHints ? settings.shortcutHintsPlacement : null,
      content: (
        <details className="shortcut-hints" aria-label={t(settings.locale, "keyboardShortcuts")}><summary data-interactive="true">{t(settings.locale, "keyboardShortcuts")}</summary>
          {([["home", "homeShortcut"], ["renameWindow", "renameWindow"], ["closeWindow", "closeWindow"], ["toggleFullscreen", "toggleFullscreen"],
            ["focusUp", "keyboardFocusUp"]] as const).map(([action, label]) => (
            <div key={action}><kbd>{displayShortcutBinding(settings.shortcuts[action], window.canvasTTY.window.isMacOS)}</kbd><span>{t(settings.locale, label)}</span></div>
          ))}
          <div><kbd>{t(settings.locale, "shortcutShiftDrag")}</kbd><span>{t(settings.locale, "marqueeSelectionHint")}</span></div>
          {settings.canvasWheelCaptureMode === "key" && settings.canvasWheelOverride !== null && (
            <div><kbd>{displayCanvasNavigationBinding(settings.canvasWheelOverride, window.canvasTTY.window.isMacOS)}</kbd>
              <span>{t(settings.locale, "canvasWheelOverrideHint")}</span></div>
          )}
          {settings.canvasNavigationOverride !== null && (
            <div><kbd>{displayCanvasNavigationBinding(settings.canvasNavigationOverride, window.canvasTTY.window.isMacOS)}</kbd>
              <span>{t(settings.locale, "canvasNavigationOverrideHint")}</span></div>
          )}
          <button className="shortcut-hints__more" type="button" data-interactive="true"
            aria-haspopup="dialog" onClick={(event) => void openHudDialog(event.currentTarget, props.onOpenShortcutReference)}>
            {t(settings.locale, "viewAllShortcuts")}
            <UiIcon name="app-window" size="1.27em" />
          </button>
        </details>
      )
    }
  ];
  const canvas = (
    <div
      ref={viewport}
      data-theme-background={themeBackground ?? (packBackground || isWallpaperId(settings.canvasBackground) ? "custom" : undefined)}
      style={themeBackground || packBackground ? { backgroundImage: packBackground && !backgroundMedia?.animated ? `url("${packBackground}")` : undefined, backgroundSize: settings.canvasBackgroundFit ?? "cover" } : undefined}
      className={`workspace pattern-${settings.pattern} ${props.duoCursorEnabled ? "workspace--duo-cursor" : ""} ${pointerNavigation.panning ? "workspace--panning" : ""} ${wheelNavigation.zooming ? "workspace--zooming" : ""} ${wheelNavigation.wheelPanning ? "workspace--wheel-panning" : ""} ${canvasOverrideActive ? "workspace--canvas-override" : ""} ${autoSortMarked.size > 0 ? "workspace--auto-sorting" : ""}`}
      onPointerDownCapture={(event) => {
        if (openRadialLauncher(event)) return;
        const element = event.target as HTMLElement;
        if (event.button === 0) {
          const layerId = element.closest<HTMLElement>("[data-canvas-layer-id]")?.dataset.canvasLayerId;
          if (layerId) raiseLayer(layerId);
        }
        if (remarkDraft?.picking && event.button === 0) {
          const materialId = element.closest<HTMLElement>("[data-material-id]")?.dataset.materialId;
          const material = materialId ? renderedMaterials.find((candidate) => candidate.id === materialId) : null;
          if (material && remarkPickable(material) && !element.closest(".material-annotator, .material-text__scroller")) {
            event.preventDefault();
            event.stopPropagation();
            remarkActions.draw(material.id, { kind: "whole" });
            return;
          }
        }
        if (contextMenu && !element.closest(".canvas-menu")) setContextMenu(null);
        if (regionEditor && !element.closest(".canvas-region-editor")) setRegionEditor(null);
        if (pointerNavigation.handlePointerDownCapture(event)) return;
        const target = canvasWidgetTarget(event.target);
        if (target.focusableWidgetId !== null) {
          focusController.cancelHover();
          focusController.focus(target.focusableWidgetId, "explicit");
        }
        if (!element.closest(".terminal-card, .browser-card")) onClearCanvasSelection();
      }}
      onClickCapture={(event) => {
        if (!pointerNavigation.handleClickCapture(event)) focusController.handleClick(event);
      }}
      onAuxClickCapture={pointerNavigation.handleAuxClickCapture}
      onPointerOverCapture={focusController.handlePointerOver}
      onPointerOutCapture={focusController.handlePointerOut}
      onPointerDown={pointerNavigation.handlePointerDown}
      onPointerMove={(event) => {
        lastPointerClient.current = { x: event.clientX, y: event.clientY };
        pointerNavigation.handlePointerMove(event);
      }}
      onPointerMoveCapture={pointerNavigation.handlePointerMoveCapture}
      onPointerUp={pointerNavigation.handlePointerEnd}
      onPointerUpCapture={pointerNavigation.handlePointerEndCapture}
      onPointerCancel={pointerNavigation.handlePointerCancel}
      onPointerCancelCapture={pointerNavigation.handlePointerCancel}
      onPointerLeave={pointerNavigation.handlePointerLeave}
      onContextMenu={(event) => {
        if (suppressNextContextMenu.current) {
          suppressNextContextMenu.current = false;
          event.preventDefault();
          return;
        }
        const element = event.target as HTMLElement;
        const regionId = element.closest<HTMLElement>("[data-canvas-region-id]")?.dataset.canvasRegionId;
        const noteId = element.closest<HTMLElement>("[data-sticky-note-id]")?.dataset.stickyNoteId;
        const materialId = element.closest<HTMLElement>("[data-material-id]")?.dataset.materialId;
        const hit: CanvasContextHit = element.closest("textarea, input, [contenteditable='true'], .terminal-card, .plugin-canvas-card, .browser-card")
          ? "native"
          : noteId
            ? "note"
            : materialId
              ? "material"
              : regionId
                ? "region"
                : element.closest(".home-zone, .canvas-overlays, .canvas-menu, .canvas-region-editor, [data-interactive='true']")
                  ? "blocked"
                  : "empty";
        const kind = routeCanvasContextMenu(hit, homeEditing);
        if (!kind) return;
        event.preventDefault();
        setRegionEditor(null);
        setCommandPaletteOpen(false);
        const nextContextMenu: CanvasMenuState = {
          kind,
          position: menuPosition(event.clientX, event.clientY),
          worldPoint: worldPoint(event.clientX, event.clientY),
          targetId: kind === "region" ? regionId : kind === "note" ? noteId : kind === "material" ? materialId : undefined
        };
        if (radialLauncher) {
          pendingRadialContextMenu.current ??= nextContextMenu;
          return;
        }
        setContextMenu(nextContextMenu);
      }}
      onDragOver={(event) => {
        if (homeEditing || !acceptsMaterialDrop(event)) return;
        event.preventDefault();
        event.dataTransfer.dropEffect = "copy";
      }}
      onDrop={(event) => {
        if (homeEditing || !acceptsMaterialDrop(event)) return;
        event.preventDefault();
        onAddMaterialFiles(Array.from(event.dataTransfer.files), worldPoint(event.clientX, event.clientY));
      }}
    >
      {isWallpaperId(settings.canvasBackground) && <WallpaperView id={settings.canvasBackground} className="workspace__live-background" paused={settings.canvasBackgroundPaused} />}
      {packBackground && backgroundMedia?.animated && <SkinMediaView key={packBackground} src={packBackground}
        media={backgroundMedia} className="workspace__live-background"
        errorLabel={settings.locale === "ru" ? "Не удалось воспроизвести фон. Выберите другой файл в настройках оформления." : "Background playback failed. Choose another file in Appearance settings."}
        paused={settings.canvasBackgroundPaused}
        style={{ "--skin-background-fit": settings.canvasBackgroundFit ?? "cover" } as React.CSSProperties} />}
      <div ref={scene} className="workspace__scene">
        <div className={`workspace__regions ${homeEditing ? "workspace__windows--hidden" : ""}`} aria-hidden={homeEditing}>
          {renderedCanvasRegions.map((region) => (
            <CanvasRegionCard
              key={region.id}
              region={region}
              camera={camera}
              snapEnabled={settings.snapToGrid}
              snapTargets={[
                homeBounds,
                ...renderedCanvasRegions
                  .filter((candidate) => candidate.id !== region.id)
                  .map((candidate) => ({ position: candidate.position, size: candidate.size }))
              ]}
              onBoundsChange={onCanvasRegionBoundsChange}
              onMovePreview={updateRegionMovePreview}
            />
          ))}
        </div>
        {(!props.sharedWorkspace || props.sharedDocument) && <HomeZone
          settings={settings}
          mediaData={mediaData}
          sessions={sessions}
          limits={limits}
          limitsLoadState={limitsLoadState}
          limitAccountProfiles={props.limitAccountProfiles}
          plugins={plugins}
          editing={homeEditing}
          onOpenSettings={onOpenSettings}
          onOpenAgent={onOpenAgent}
          onOpenContainers={onOpenContainers}
          onOpenTerminal={onOpenTerminal}
          onOpenBrowser={() => onOpenBrowser()}
          onOpenExplorer={onOpenExplorer}
          onFocusSession={focusSessionFromHome}
          onRequestMedia={onRequestMedia}
          onRemoveMedia={onRemoveMedia}
          onSettingsChange={onHomeSettingsChange}
          onHomeTimeEditorPresenceChange={props.onHomeTimeEditorPresenceChange}
          onLayoutChange={onHomeLayoutChange}
          onGridSizeChange={onHomeGridSizeChange}
          onPluginError={onPluginError}
          captureCanvasWheelOverWidgets={routeWidgetWheelToCanvas}
          focusedWidgetId={widgetFocus.id}
          onWidgetFocus={(id) => {
            focusController.cancelHover();
            focusController.focus(id, "explicit");
          }}
          onWidgetHoverChange={(id, active) => {
            if (active) focusController.scheduleHover(id);
            else focusController.cancelHover(id);
          }}
          onPluginCanvasWheel={wheelNavigation.applyCanvasWheel}
        />}
        <div className={`workspace__windows ${homeEditing ? "workspace__windows--hidden" : ""}`} aria-hidden={homeEditing}>
          {surfacesMounted && renderedSessions
            .map((session) => (
              <PersistentTerminalCardHost key={session.id} fullscreen={fullscreenSessionId === session.id} fullscreenLayer={fullscreenLayer}>
                {renderTerminalCard(session, fullscreenSessionId === session.id)}
              </PersistentTerminalCardHost>
            ))}
          {surfacesMounted && renderedPluginCanvas.map((instance) => {
            const plugin = plugins.find((candidate) => candidate.manifest.id === instance.pluginId && candidate.enabled);
            const contribution = plugin?.manifest.contributions.find((candidate) => candidate.id === instance.contributionId);
            if (!plugin || !contribution || contribution.kind !== "canvas-app") return null;
            return (
              <PluginCanvasCard
                key={instance.id}
                instance={withGroupNudge(pluginLayerId(instance.id), instance)}
                plugin={plugin}
                contribution={contribution}
                locale={settings.locale}
                palette={settings.palette}
                camera={camera}
                stackIndex={canvasLayerZIndex(layerOrder, pluginLayerId(instance.id))}
                snapEnabled={settings.snapToGrid}
                sessions={sessions}
                limits={limits}
                getSnapTargets={snapTargets.forLayer(pluginLayerId(instance.id))}
                onActivate={() => {
                  raiseLayer(pluginLayerId(instance.id));
                  focusController.focus(pluginCanvasWidgetId(instance.id), "explicit");
                  onFocusPluginCanvas(instance.id);
                }}
                onBoundsChange={onPluginCanvasBoundsChange}
                onDispose={onDisposePluginCanvas}
                onOpenLauncher={(provider) => launchAt(provider)}
                onError={onPluginError}
                captureCanvasWheelOverWidgets={routeWidgetWheelToCanvas || widgetFocus.id !== pluginCanvasWidgetId(instance.id)}
                onWidgetFocus={() => {
                  raiseLayer(pluginLayerId(instance.id));
                  focusController.cancelHover();
                  focusController.focus(pluginCanvasWidgetId(instance.id), "explicit");
                }}
                onWidgetHoverChange={(active) => {
                  if (active) focusController.scheduleHover(pluginCanvasWidgetId(instance.id));
                  else focusController.cancelHover(pluginCanvasWidgetId(instance.id));
                }}
                onCanvasWheel={wheelNavigation.applyCanvasWheel}
                groupSelected={marqueeSelection.has(pluginLayerId(instance.id)) || autoSortMarked.has(pluginLayerId(instance.id))}
                hidden={homeEditing}
                nativeSurface={window.canvasTTY.window.platform === "linux" && plugin.manifest.permissions.includes("desktop:embed") ? {
                  visible: nativeContentVisible,
                  overlays: popoverRect ? [...overlayRects, popoverRect] : overlayRects,
                  higherLayers: layerOrder.includes(pluginLayerId(instance.id))
                    ? layerOrder.slice(layerOrder.indexOf(pluginLayerId(instance.id)) + 1) : [],
                } : undefined}
              />
            );
          })}
          {surfacesMounted && renderedBrowserCanvas && <Suspense fallback={null}>
            <BrowserCard
              browser={browser}
              bounds={withGroupNudge(browserLayerId, renderedBrowserCanvas)}
              locale={settings.locale}
              camera={camera}
              visible={nativeContentVisible}
              previewAllowed={browserPreviewAllowed}
              remarkPopoverRect={popoverRect}
              stackIndex={canvasLayerZIndex(layerOrder, browserLayerId)}
              higherLayers={higherBrowserLayers}
              uiScale={settings.uiScale}
              snapEnabled={settings.snapToGrid}
              focusActivation={settings.focusActivation}
              focused={widgetFocus.id === browserCanvasWidgetId}
              selected={browserSelected}
              showAgentPresence={settings.browserShowAgentPresence}
              hudSnapshotRects={hudSnapshotRects}
              getSnapTargets={snapTargets.forLayer(browserLayerId)}
              onBoundsChange={onBrowserBoundsChange}
              onActivate={() => {
                raiseLayer(browserLayerId);
                focusController.focusBrowser();
                onFocusBrowser();
              }}
              onSelect={() => {
                raiseLayer(browserLayerId);
                onSelectBrowser();
              }}
              onWidgetFocus={() => {
                raiseLayer(browserLayerId);
                focusController.focusBrowser();
              }}
              onWidgetHoverChange={focusController.hoverBrowser}
              onClose={onCloseBrowser}
              onError={onPluginError}
              groupSelected={marqueeSelection.has(browserLayerId) || autoSortMarked.has(browserLayerId)}
            />
          </Suspense>}
          {renderedStickyNotes.map((note) => (
            <StickyNoteCard
              key={note.id}
              note={withGroupNudge(noteLayerId(note.id), note)}
              locale={settings.locale}
              camera={camera}
              stackIndex={canvasLayerZIndex(layerOrder, noteLayerId(note.id))}
              editRequest={noteEditRequest?.id === note.id ? noteEditRequest.version : 0}
              snapEnabled={settings.snapToGrid}
              getSnapTargets={snapTargets.forLayer(noteLayerId(note.id))}
              onBoundsChange={onStickyNoteBoundsChange}
              onTextChange={onStickyNoteTextChange}
              onClose={onDeleteStickyNote}
              groupSelected={marqueeSelection.has(noteLayerId(note.id))}
            />
          ))}
          <Suspense fallback={null}>
            {renderedFileCards.map((card) => {
            const state = fileCardRuntimeFor(fileCardState, card.id);
            return (
              <WorkspaceFileCard
                key={card.id}
                camera={camera}
                cardId={card.id}
                bounds={withGroupNudge(filesLayerId(card.id), card)}
                root={state.root}
                sharedFolders={props.duoSharedFolders}
                entries={state.entries}
                childrenByDirectory={state.childrenByDirectory}
                expandedFolders={card.expandedFolders}
                activeFile={card.activeFile}
                readResult={state.readResult}
                loading={state.loading}
                error={state.error}
                rootUnavailable={state.rootUnavailable}
                quickOpenQuery={state.quickOpenQuery}
                quickOpenResults={state.quickOpenResults}
                quickOpenFocusRequest={fileQuickOpenRequest?.id === card.id ? fileQuickOpenRequest.version : 0}
                locale={settings.locale}
                stackIndex={canvasLayerZIndex(layerOrder, filesLayerId(card.id))}
                snapEnabled={settings.snapToGrid}
                getSnapTargets={snapTargets.forLayer(filesLayerId(card.id))}
                onChooseFolder={() => onChooseFileFolder(card.id)}
                onOpenDirectory={(relativePath) => onOpenFileDirectory(card.id, relativePath)}
                onOpenFile={(relativePath) => onOpenFile(card.id, relativePath)}
                onNavigateFolder={path => onNavigateFileFolder(card.id, path)}
                onPlaceFile={path => onPlaceFile(card.id, path)}
                onQuickOpen={(query) => onFileQuickOpen(card.id, query)}
                onChangeBounds={(bounds) => onFileCardBoundsChange(card.id, bounds)}
                onClose={() => onCloseFileCard(card.id)}
                onOpenLink={onOpenLink}
                groupSelected={marqueeSelection.has(filesLayerId(card.id))}
              />
            );
            })}
            {renderedMaterials.map((material) => (
              <MaterialCard
                key={material.id}
                material={withGroupNudge(materialLayerId(material.id), material)}
                locale={settings.locale}
                camera={camera}
                stackIndex={canvasLayerZIndex(layerOrder, materialLayerId(material.id))}
              snapEnabled={settings.snapToGrid}
              getSnapTargets={snapTargets.forLayer(materialLayerId(material.id))}
              groupSelected={marqueeSelection.has(materialLayerId(material.id))}
              removeRequest={materialRemoveRequest?.id === material.id ? materialRemoveRequest.version : 0}
              remarking={remarkingFor(material)}
              remarkActions={remarkActions}
              onBoundsChange={onMaterialBoundsChange}
              onRemove={onRemoveMaterial}
              onOpenMenu={openMaterialMenu}
              onAction={onMaterialCommand}
            />
          ))}

          </Suspense>
        </div>
      </div>

      {/* Fullscreen layer: rendered outside workspace__scene to avoid camera transformation */}
      <div className="workspace__fullscreen-layer" ref={setFullscreenLayer} />

      {popoverMaterial && (popoverRect || remarkDraft?.picking) && (
        <RemarkPopover
          ref={setRemarkPopover}
          locale={settings.locale}
          material={popoverMaterial}
          rect={popoverRect}
          remarkDraft={remarkDraft}
          selectedRemark={selectedRemark}
          handoffs={handoffs}
          materialNames={materialNames}
          remarkActions={remarkActions}
        />
      )}

      {pointerNavigation.marquee && (
        <div
          className="canvas-marquee"
          aria-hidden="true"
          style={{
            left: pointerNavigation.marquee.left,
            top: pointerNavigation.marquee.top,
            width: pointerNavigation.marquee.width,
            height: pointerNavigation.marquee.height
          }}
        />
      )}

      {props.sharedWorkspace && <DuoCanvasCursors camera={camera} design={settings.duoCursorDesign}
        nickname={settings.duoCursorNickname} locale={settings.locale} localEnabled={props.duoCursorEnabled !== false} />}
      {homeEditing && (
        <div className="home-editor-toolbar" data-interactive="true">
          <strong>{t(settings.locale, "homeEditor")}</strong>
          <button type="button" onClick={onCancelHomeEdit}>{settings.locale === "ru" ? "Отмена" : "Cancel"}</button>
          <button className="button-with-icon" type="button" onClick={onResetHomeLayout}><UiIcon name="reset" size={15} />{t(settings.locale, "resetHome")}</button>
          {!homeLayoutValid && <span role="status" className="home-editor-toolbar__warning">{t(settings.locale, "homeLayoutOutside")}</span>}
          <button className="home-editor-toolbar__done" type="button" disabled={!homeLayoutValid}
            title={homeLayoutValid ? undefined : t(settings.locale, "homeLayoutOutside")}
            onClick={onFinishHomeEdit}>{t(settings.locale, "doneEditing")}</button>
        </div>
      )}

      {contextMenu && CanvasContextMenu && (contextMenu.kind !== "region" || contextRegion) && (
        <CanvasContextMenu
          key={`${contextMenu.kind}:${contextMenu.targetId ?? ""}`}
          kind={contextMenu.kind}
          position={contextMenu.position}
          locale={settings.locale}
          launcherItems={settings.canvasLauncherItems}
          currentRegionColor={contextRegion?.color ?? null}
          onCreateRegion={() => {
            setRegionEditor({ mode: "create", focus: "title", position: contextMenu.position, worldPoint: contextMenu.worldPoint });
            setContextMenu(null);
          }}
          onCreateNote={() => createNote(contextMenu.worldPoint)}
          onLaunch={(provider) => launchAt(provider, menuLaunchPoint)}
          onOpenContainers={onOpenContainers ? () => {
            onOpenContainers(menuLaunchPoint);
            setContextMenu(null);
          } : undefined}
          onOpenBrowser={() => {
            onOpenBrowser(contextMenu.worldPoint);
            setContextMenu(null);
          }}
          onOpenFiles={() => {
            onOpenFiles(contextMenu.worldPoint);
            setContextMenu(null);
          }}
          onOpenSettings={() => {
            onOpenSettings();
            setContextMenu(null);
          }}
          onRenameRegion={() => {
            if (!contextMenu.targetId) return;
            setRegionEditor({ mode: "edit", focus: "title", position: contextMenu.position, regionId: contextMenu.targetId });
            setContextMenu(null);
          }}
          onChangeRegionColor={(color) => {
            if (!contextRegion) return;
            onChangeCanvasRegion({ ...contextRegion, color });
            setContextMenu(null);
          }}
          onDeleteRegion={() => {
            if (contextMenu.targetId) onDeleteCanvasRegion(contextMenu.targetId);
            setContextMenu(null);
          }}
          onEditNote={() => {
            if (contextMenu.targetId) {
              raiseLayer(noteLayerId(contextMenu.targetId));
              setNoteEditRequest((current) => ({ id: contextMenu.targetId!, version: (current?.version ?? 0) + 1 }));
            }
            setContextMenu(null);
          }}
          onBringNoteToFront={() => {
            if (contextMenu.targetId) raiseLayer(noteLayerId(contextMenu.targetId));
            setContextMenu(null);
          }}
          onDeleteNote={() => {
            if (contextMenu.targetId) onDeleteStickyNote(contextMenu.targetId);
            setContextMenu(null);
          }}
          materialHasLocation={Boolean(materials.find((material) => material.id === contextMenu.targetId)?.location)}
          onAddFiles={() => pickMaterialsAt(contextMenu.worldPoint)}
          onPasteFiles={() => pasteMaterialsAt(contextMenu.worldPoint)}
          onPinMaterial={() => {
            if (contextMenu.targetId) onMaterialCommand(contextMenu.targetId, "pin");
            setContextMenu(null);
          }}
          onSendMaterial={remarks.some((remark) => remark.target.materialId === contextMenu.targetId && remarkNeedsWork(remark)) ? () => {
            if (contextMenu.targetId) onSendMaterialRemarks(contextMenu.targetId);
            setContextMenu(null);
          } : null}
          onRevealMaterial={() => {
            if (contextMenu.targetId) onMaterialCommand(contextMenu.targetId, "reveal");
            setContextMenu(null);
          }}
          onCopyMaterialPath={() => {
            if (contextMenu.targetId) onMaterialCommand(contextMenu.targetId, "copy-path");
            setContextMenu(null);
          }}
          onBringMaterialToFront={() => {
            if (contextMenu.targetId) raiseLayer(materialLayerId(contextMenu.targetId));
            setContextMenu(null);
          }}
          onRemoveMaterial={() => {
            const id = contextMenu.targetId;
            if (id) {
              raiseLayer(materialLayerId(id));
              setMaterialRemoveRequest((current) => ({ id, version: (current?.version ?? 0) + 1 }));
            }
            setContextMenu(null);
          }}
          onSendRemarks={remarks.some((remark) => remarkNeedsWork(remark)) ? () => {
            setCommandPaletteOpen(false);
            onSendAllRemarks();
          } : null}
          autoSort={{
            bounds: boundsByLayer,
            selection: marqueeSelection,
            home: homeBounds,
            region: contextRegion ?? undefined,
            regions: renderedCanvasRegions.filter((region) => region.id !== contextRegion?.id),
            sessions,
            pluginCanvas: renderedPluginCanvas,
            plugins,
            snapToGrid: settings.snapToGrid,
            state: contextRegion ? regionAutoSortStates.get(contextRegion.id) ?? NO_AUTO_SORT : autoSortState,
            setState: contextRegion
              ? (state) => setRegionAutoSortStates((current) => new Map(current).set(contextRegion.id, state))
              : setAutoSortState,
            commit: commitLayerBounds,
            mark: setAutoSortMarked,
            onError: onPluginError
          }}
          onClose={() => setContextMenu(null)}
        />
      )}

      {radialLauncher && (
        <RadialLauncher
          anchor={radialLauncher.anchor}
          pointerAnchor={radialLauncher.pointerAnchor}
          items={settings.radialLauncherItems}
          locale={settings.locale}
          pointerId={radialLauncher.pointerId}
          onActivate={activateRadialItem}
          onClose={closeRadialLauncher}
        />
      )}

      {regionEditor && (regionEditor.mode === "create" || editedRegion) && (
        <CanvasRegionMenu
          key={regionEditor.mode === "create" ? "create" : `edit:${regionEditor.regionId}:${regionEditor.focus}`}
          mode={regionEditor.mode}
          focus={regionEditor.focus}
          position={regionEditor.position}
          initialTitle={regionEditor.mode === "create" ? t(settings.locale, "canvasRegionDefaultName") : editedRegion!.title}
          initialColor={regionEditor.mode === "create" ? CANVAS_REGION_COLORS[0] : editedRegion!.color}
          locale={settings.locale}
          onSubmit={(title, color) => {
            if (regionEditor.mode === "create") {
              onCreateCanvasRegion(canvasRegionAtPoint(title, color, regionEditor.worldPoint, crypto.randomUUID()));
            } else if (editedRegion) {
              onChangeCanvasRegion({ ...editedRegion, title, color });
            }
            setRegionEditor(null);
          }}
          onClose={() => setRegionEditor(null)}
        />
      )}

      {commandPaletteOpen && CanvasCommandPalette && (
        <CanvasCommandPalette
          locale={settings.locale}
          sessions={sessions}
          launcherItems={settings.canvasLauncherItems}
          onFocusSession={(session) => {
            raiseLayer(terminalLayerId(session.id));
            focusController.focus(terminalCanvasWidgetId(session.id), "explicit");
            onFocusSession(session);
          }}
          onLaunch={(provider) => launchAt(provider, viewportCenterWorldPoint())}
          onCreateRegion={() => {
            setCommandPaletteOpen(false);
            setRegionEditor({ mode: "create", focus: "title", position: centerMenuPosition(), worldPoint: viewportCenterWorldPoint() });
          }}
          onCreateNote={() => createNote(viewportCenterWorldPoint())}
          onAddFiles={() => pickMaterialsAt(viewportCenterWorldPoint())}
          onPasteFiles={() => pasteMaterialsAt(viewportCenterWorldPoint())}
          onFitCanvas={fitCanvas}
          onOpenBrowser={() => onOpenBrowser(viewportCenterWorldPoint())}
          onOpenFiles={() => onOpenFiles(viewportCenterWorldPoint())}
          onOpenSettings={onOpenSettings}
          onClose={() => setCommandPaletteOpen(false)}
        />
      )}

      <div className="canvas-overlays" ref={attachOverlays}>
        {(["top-center", ...CANVAS_OVERLAY_PLACEMENTS] as const).map((placement) => (
          <div className={`canvas-overlay-slot canvas-overlay-slot--${placement}`} key={placement}
            data-hud-placement={placement} />
        ))}
      </div>
    </div>
  );
  return <>
    {canvas}
    <HudPointerNavigation.Provider value={pointerNavigation}>
      {hudPanels.map(({ id, placement, content }, order) => placement && (
        <CanvasHudPanel key={id} id={id} style={{ order }}
          placement={hudRoot?.querySelector<HTMLElement>(`[data-hud-placement="${placement}"]`) ?? null}>
          {content}
        </CanvasHudPanel>
      ))}
    </HudPointerNavigation.Provider>
  </>;
}

/** The Files card reads its zoom from the camera store, so a pan or zoom re-renders only the card, not the canvas. */
function WorkspaceFileCard({ camera, ...props }: Omit<FileBrowserCardProps, "zoom"> & { camera: CameraStore }): React.JSX.Element {
  const zoom = useCameraSelector(camera, (value) => value.zoom);
  return <FileBrowserCard {...props} zoom={zoom} />;
}

function copyBounds(bounds: SessionBounds): SessionBounds {
  return {
    position: { ...bounds.position },
    size: { ...bounds.size }
  };
}

function containedBounds<T extends SessionBounds & { id: string }>(
  items: readonly T[],
  region: CanvasRegion
): ReadonlyMap<string, SessionBounds> {
  return new Map(items
    .filter((item) => boundsInsideRegion(item, region))
    .map((item) => [item.id, copyBounds(item)]));
}

function shouldKeepCanvasContextMenu(target: EventTarget | null): boolean {
  return target instanceof Element && Boolean(target.closest(
    "textarea, input, select, [contenteditable='true'], .terminal-card, .plugin-canvas-card, .browser-card, .home-zone, .canvas-overlays, .canvas-menu, .canvas-region-editor, [data-sticky-note-id], [data-material-id], [data-interactive='true']"
  ));
}

function acceptsMaterialDrop(event: React.DragEvent<HTMLElement>): boolean {
  return event.dataTransfer.types.includes("Files")
    && !(event.target instanceof Element && event.target.closest(
      "[data-canvas-layer-id], .home-zone, .canvas-overlays, .canvas-menu, .canvas-region-editor, .home-editor-toolbar"
    ));
}
