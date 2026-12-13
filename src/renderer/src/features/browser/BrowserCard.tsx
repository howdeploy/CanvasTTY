import {useDuoWorkspace} from "../duo/duoWorkspaceRuntime";
import {DuoRemoteBrowser} from "../duo/DuoRemoteBrowser";
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { summaryScaleForZoom, useCameraSelector, type CameraStore } from "../workspace/cameraStore";
import type {
  AgentPresenceSnapshot,
  BrowserCanvasFreezeFrameEvent,
  BrowserCanvasState,
  BrowserCardOcclusion,
  BrowserDownloadSnapshot,
  BrowserSnapshot,
  BrowserTabAction,
  BrowserTabSnapshot,
  BrowserViewportBounds,
  BrowserViewportClipBounds,
  BrowserViewportSurface,
  FocusActivation,
  LocaleId,
  Point,
  SessionBounds
} from "../../../../shared/contracts";
import { BROWSER_PROVIDER_COLORS } from "../../../../shared/contracts";
import { browserTabShortcut } from "../../../../shared/browserTabShortcut";
import { UiIcon } from "../../components/UiIcon";
import { t } from "../../lib/i18n";
import { shouldActivateCanvasFromClick } from "../workspace/focus";
import { snapMove, snapResize, type ResizeDirection } from "../workspace/snap";
import { boundsChanged, isGroupDragCapture } from "../workspace/canvasSelectionGesture";
import { browserCanvasWidgetId } from "../workspace/canvasWidgetFocus";
import { browserCardPresentation } from "./browserCardPresentation";
import { browserViewportEdges, type BrowserViewportEdges } from "../../../../shared/browserViewportCoverage";
import { canvasCardOcclusions } from "../workspace/canvasStacking";

interface BrowserCardProps {
  browser: BrowserSnapshot;
  bounds: BrowserCanvasState;
  locale: LocaleId;
  /** The canvas camera: drags read its zoom when they move; rendering subscribes to what it needs. */
  camera: CameraStore;
  visible: boolean;
  previewAllowed?: boolean;
  remarkPopoverRect?: SessionBounds | null;
  stackIndex: number;
  higherLayers: readonly string[];
  uiScale: number;
  snapEnabled: boolean;
  focusActivation: FocusActivation;
  focused: boolean;
  selected: boolean;
  showAgentPresence: boolean;
  hudSnapshotRects: readonly BrowserViewportClipBounds[] | null;
  /** The current layout's snap targets for this card; asked once when a drag or resize starts. */
  getSnapTargets(): readonly SessionBounds[];
  onBoundsChange(bounds: BrowserCanvasState): void;
  onActivate(): void;
  onSelect(): void;
  onWidgetFocus(): void;
  onWidgetHoverChange(active: boolean): void;
  onClose(): void;
  onError(message: string): void;
  /** True while this card is part of the marquee selection. */
  groupSelected?: boolean;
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

type BrowserPanel = "downloads" | "close-all" | null;

const RESIZE_DIRECTIONS: ResizeDirection[] = ["n", "ne", "e", "se", "s", "sw", "w", "nw"];
let nextFrameViewportGeneration = 0;

export function BrowserCard({
  browser,
  bounds,
  locale,
  camera: cameraStore,
  visible,
  previewAllowed = visible,
  remarkPopoverRect = null,
  stackIndex,
  higherLayers,
  uiScale,
  snapEnabled,
  focusActivation,
  focused,
  selected,
  showAgentPresence,
  hudSnapshotRects,
  getSnapTargets,
  onBoundsChange,
  onActivate,
  onSelect,
  onWidgetFocus,
  onWidgetHoverChange,
  onClose,
  onError,
  groupSelected = false
}: BrowserCardProps): React.JSX.Element {
  const duo=useDuoWorkspace();
  const remote=Boolean(duo.reply?.state.role==="guest"&&duo.reply.state.documentSync);
  const dragState = useRef<DragState | null>(null);
  const resizeState = useRef<ResizeState | null>(null);
  const viewport = useRef<HTMLDivElement>(null);
  const higherCards = useRef<HTMLElement[] | null>(null);
  const lastFrameViewport = useRef({ width: 0, height: 0, zoom: 0, pixelRatio: 0, generation: 0 });
  const addressFocused = useRef(false);
  const [position, setPosition] = useState(bounds.position);
  const [size, setSize] = useState(bounds.size);
  const liveBounds = useRef<SessionBounds>(bounds);
  const deferredBounds = useRef<SessionBounds | null>(null);
  const activeTab = browser.tabs.find((tab) => tab.id === browser.activeTabId) ?? null;
  const [address, setAddress] = useState(activeTab?.url ?? "");
  const [panel, setPanel] = useState<BrowserPanel>(null);
  const [dialogPrompt, setDialogPrompt] = useState("");
  const [freezeFrame, setFreezeFrame] = useState<BrowserCanvasFreezeFrameEvent | null>(null);
  const [composition, setComposition] = useState<{ cardOcclusion?: BrowserCardOcclusion; generation: number }>({ generation: 0 });
  // The native page view follows the card on screen, so this card renders on every camera move.
  const camera = useCameraSelector(cameraStore, (current) => current);
  const zoom = camera.zoom;
  const summaryScale = summaryScaleForZoom(zoom);
  const summaryMode = summaryScale > 1;
  const activeAgents = useMemo(
    () => mergeAgents(activeTab?.agents ?? [], browser.agents.filter((agent) => agent.currentTabId === activeTab?.id)),
    [activeTab?.agents, activeTab?.id, browser.agents]
  );
  const recentDownloads = useMemo(
    () => [...browser.downloads].sort((left, right) => right.startedAt - left.startedAt),
    [browser.downloads]
  );
  const activeDownloadCount = recentDownloads.filter((download) => (
    download.status === "pending" || download.status === "progressing"
  )).length;
  const pageUnavailable = activeTab?.status === "crashed";
  const surface: BrowserViewportSurface = !previewAllowed ? "hidden"
    : summaryMode || pageUnavailable || !activeTab ? "placeholder"
    : !visible || panel !== null || browser.pendingDialog !== null ? "snapshot"
    : "native";
  const nativeViewVisible = surface === "native";
  const presentation = browserCardPresentation({
    tab: activeTab,
    frame: freezeFrame,
    surface,
    cardOcclusion: composition.cardOcclusion,
    viewportGeneration: composition.generation
  });
  const freezeFrameVisible = presentation.kind !== "live";
  const freezeFrameDataUrl = presentation.dataUrl;
  // A sleeping tab has no page behind the card: its last picture stands in until it reloads.
  const sleepPreview = activeTab?.lifecycle === "sleeping" ? safeFavicon(activeTab.preview ?? null) : null;

  useEffect(() => {
    if (dragState.current || resizeState.current) {
      deferredBounds.current = bounds;
      return;
    }
    deferredBounds.current = null;
    liveBounds.current = bounds;
    setPosition(bounds.position);
    setSize(bounds.size);
  }, [bounds]);

  const addressTab = useRef(activeTab?.id);
  useEffect(() => {
    if (!addressFocused.current || addressTab.current !== activeTab?.id) setAddress(activeTab?.url ?? "");
    addressTab.current = activeTab?.id;
  }, [activeTab?.id, activeTab?.url]);

  useEffect(() => {
    setDialogPrompt(browser.pendingDialog?.defaultPrompt ?? "");
  }, [browser.pendingDialog?.defaultPrompt, browser.pendingDialog?.openedAt]);

  const duoFooter = Boolean(duo.reply?.state.fullCanvas && duo.reply.state.role !== "idle");
  const [coveredByPendingHud, setCoveredByPendingHud] = useState(false);
  const lastReportedHudCoverage = useRef(false);
  const hudState = useRef({ hudSnapshotRects, duoFooter });
  hudState.current = { hudSnapshotRects, duoFooter };

  const viewportState = useRef({ surface, zoom, showAgentPresence, remarkPopoverRect });
  viewportState.current = { surface, zoom, showAgentPresence, remarkPopoverRect };

  const reportViewport = useCallback((): void => {
    const element = viewport.current;
    if (!element || !higherCards.current) return;
    const bounds = element.getBoundingClientRect();
    // A pan can add floating-point noise to the width of a transformed DOM rectangle.
    const rect = {
      left: bounds.left, top: bounds.top, right: bounds.right, bottom: bounds.bottom,
      width: Math.round(bounds.width * 256) / 256,
      height: Math.round(bounds.height * 256) / 256
    };
    const clipRect = element.closest<HTMLElement>(".workspace")?.getBoundingClientRect();
    const state = viewportState.current;
    const { hudSnapshotRects, duoFooter } = hudState.current;
    // An unmeasured HUD is unsafe. Measured controls still in the owner document
    // use preview coverage until they move to their native views.
    const covered = state.surface === "native" && hudSnapshotRects === null;
    if (lastReportedHudCoverage.current !== covered) {
      lastReportedHudCoverage.current = covered;
      setCoveredByPendingHud(covered);
    }
    let coverage: Pick<BrowserViewportBounds, "cardOcclusion" | "cardOcclusions"> = {};
    if (clipRect && !covered && (state.surface === "native" || state.surface === "snapshot")) {
      const higherRects: BrowserViewportEdges[] = higherCards.current.map((card) => card.getBoundingClientRect());
      for (const hud of hudSnapshotRects ?? []) higherRects.push(browserViewportEdges(hud));
      const popover = state.remarkPopoverRect;
      if (popover) higherRects.push(browserViewportEdges({
        x: clipRect.left + popover.position.x, y: clipRect.top + popover.position.y,
        ...popover.size
      }));
      coverage = canvasCardOcclusions(rect, clipRect, higherRects);
    }
    const { width, height } = rect;
    const { zoom } = state;
    const pixelRatio = window.devicePixelRatio;
    const previous = lastFrameViewport.current;
    if (previous.width !== width || previous.height !== height || previous.zoom !== zoom || previous.pixelRatio !== pixelRatio) {
      lastFrameViewport.current = { width, height, zoom, pixelRatio, generation: ++nextFrameViewportGeneration };
    }
    const { generation } = lastFrameViewport.current;
    setComposition((current) => current.cardOcclusion === coverage.cardOcclusion && current.generation === generation
      ? current : { cardOcclusion: coverage.cardOcclusion, generation });
    window.canvasTTY.browser.setViewport({
      x: rect.left,
      y: rect.top,
      width: rect.width,
      height: rect.height,
      surface: covered ? "hidden" : state.surface,
      ...(clipRect ? {
        clipBounds: {
          x: clipRect.left,
          y: clipRect.top,
          width: clipRect.width,
          height: clipRect.height
        }
      } : {}),
      ...(duoFooter ? { duoFooter: true } : {}),
      canvasScale: state.zoom,
      showAgentPresence: state.showAgentPresence,
      ...coverage,
      frameViewportGeneration: generation
    });
  }, []);

  useLayoutEffect(() => window.canvasTTY.browser.onCanvasFreezeFrame((event) => {
    // The frame can arrive before React renders the matching tab and document.
    // Presentation checks identity when it uses the frame.
    setFreezeFrame((current) => current && event.generation <= current.generation ? current : event);
  }), []);

  useLayoutEffect(() => {
    reportViewport();
  }, [camera.x, camera.y, duoFooter, hudSnapshotRects, position, remarkPopoverRect, reportViewport, showAgentPresence, size, surface, zoom]);

  useLayoutEffect(() => {
    const element = viewport.current;
    const workspace = element?.closest<HTMLElement>(".workspace");
    const windows = element?.closest<HTMLElement>(".workspace__windows");
    if (!element || !workspace || !windows) return;
    const resize = new ResizeObserver(reportViewport);
    const move = new MutationObserver(reportViewport);
    let transformFrame: number | undefined;
    const reportTransform = (): void => {
      transformFrame = undefined;
      reportViewport();
      // A transform transition moves the card without further style mutations.
      if (higherCards.current?.some((card) => card.getAnimations().some((animation) =>
        animation instanceof CSSTransition && animation.transitionProperty === "transform"
        && (animation.pending || animation.playState === "running")
      ))) {
        transformFrame = requestAnimationFrame(reportTransform);
      }
    };
    const watchTransition = (event: TransitionEvent): void => {
      if (transformFrame === undefined && event.propertyName === "transform"
        && higherCards.current?.some((card) => card === event.target)) {
        transformFrame = requestAnimationFrame(reportTransform);
      }
    };
    const observeHigherCards = (): void => {
      for (const card of higherCards.current ?? []) resize.unobserve(card);
      move.disconnect();
      higherCards.current = higherLayers.flatMap((id) => {
        const card = windows.querySelector<HTMLElement>(`[data-canvas-layer-id="${CSS.escape(id)}"]`);
        return card ? [card] : [];
      });
      for (const card of higherCards.current) {
        resize.observe(card);
        move.observe(card, { attributes: true, attributeFilter: ["style", "class"] });
      }
      if (transformFrame === undefined) reportTransform();
      else reportViewport();
    };
    resize.observe(element);
    resize.observe(workspace);
    const children = new MutationObserver(observeHigherCards);
    children.observe(windows, { childList: true });
    windows.addEventListener("transitionrun", watchTransition);
    observeHigherCards();
    window.addEventListener("resize", reportViewport);
    return () => {
      resize.disconnect();
      move.disconnect();
      children.disconnect();
      windows.removeEventListener("transitionrun", watchTransition);
      if (transformFrame !== undefined) cancelAnimationFrame(transformFrame);
      higherCards.current = null;
      window.removeEventListener("resize", reportViewport);
    };
  }, [higherLayers, reportViewport]);

  useEffect(() => () => {
    window.canvasTTY.browser.setViewport({
      x: 0,
      y: 0,
      width: 0,
      height: 0,
      surface: "hidden",
      canvasScale: 1,
      showAgentPresence: false
    });
  }, []);

  useLayoutEffect(() => {
    window.canvasTTY.browser.setInputFocused(focused && surface === "native" && !composition.cardOcclusion);
  }, [focused, surface, composition.cardOcclusion]);

  useEffect(() => () => window.canvasTTY.browser.setInputFocused(false), []);

  useEffect(() => window.canvasTTY.browser.onCanvasPointer((event) => {
    if (event.tabId !== browser.activeTabId) return;
    if (event.type === "enter") {
      onWidgetHoverChange(true);
      return;
    }
    if (event.type === "leave") {
      onWidgetHoverChange(false);
      return;
    }
    if (event.type === "down") {
      onWidgetFocus();
      onSelect();
      window.canvasTTY.browser.focus();
      return;
    }
    if (shouldActivateCanvasFromClick(focusActivation, event.clickCount)) onActivate();
  }), [browser.activeTabId, focusActivation, onActivate, onSelect, onWidgetFocus, onWidgetHoverChange]);

  useEffect(() => {
    if (!focused || !nativeViewVisible || composition.cardOcclusion) return;
    const frame = requestAnimationFrame(() => {
      if (!addressFocused.current) window.canvasTTY.browser.focus();
    });
    return () => cancelAnimationFrame(frame);
  }, [focused, nativeViewVisible, composition.cardOcclusion]);

  const startDrag = (event: React.PointerEvent<HTMLElement>): void => {
    if (event.button !== 0 || (event.target as HTMLElement).closest("button, input, [data-browser-action]")) return;
    try { event.currentTarget.setPointerCapture(event.pointerId); } catch {}
    dragState.current = {
      pointerId: event.pointerId,
      startClient: { x: event.clientX, y: event.clientY },
      startBounds: liveBounds.current,
      snapTargets: snapEnabled ? getSnapTargets() : []
    };
  };

  const drag = (event: React.PointerEvent<HTMLElement>, final = false): void => {
    const state = dragState.current;
    if (!state || state.pointerId !== event.pointerId) return;
    // A buttonless move is a hover, not a drag.
    if (event.buttons === 0 && !final) return;
    if (event.clientX === state.startClient.x && event.clientY === state.startClient.y) {
      applyBounds(state.startBounds);
      return;
    }
    const rawPosition = {
      x: state.startBounds.position.x + (event.clientX - state.startClient.x) / cameraStore.get().zoom,
      y: state.startBounds.position.y + (event.clientY - state.startClient.y) / cameraStore.get().zoom
    };
    applyBounds({
      position: snapEnabled ? snapMove(rawPosition, state.startBounds.size, state.snapTargets) : rawPosition,
      size: state.startBounds.size
    });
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
    finishGesture(state.startBounds);
  };

  // A group drag takes pointer capture without a pointerup; drop local state and restore
  // the pre-drag bounds so the group preview is not doubled. Other capture losses or
  // pointercancel commit the last valid live bounds instead of reverting the move.
  const cancelDrag = (event?: React.PointerEvent<HTMLElement>): void => {
    const state = dragState.current;
    if (!state || (event && state.pointerId !== event.pointerId)) return;
    dragState.current = null;
    if (isGroupDragCapture(event)) {
      const restore = deferredBounds.current ?? state.startBounds;
      deferredBounds.current = null;
      applyBounds(restore);
      return;
    }
    if (boundsChanged(state.startBounds, liveBounds.current)) {
      deferredBounds.current = null;
      onBoundsChange(liveBounds.current);
      return;
    }
    reconcileDeferredBounds();
  };

  const cancelResize = (event?: React.PointerEvent<HTMLDivElement>): void => {
    const state = resizeState.current;
    if (!state || (event && state.pointerId !== event.pointerId)) return;
    resizeState.current = null;
    if (boundsChanged(state.startBounds, liveBounds.current)) {
      deferredBounds.current = null;
      onBoundsChange(liveBounds.current);
      return;
    }
    reconcileDeferredBounds();
  };

  const startResize = (event: React.PointerEvent<HTMLDivElement>, direction: ResizeDirection): void => {
    if (event.button !== 0) return;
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

  const resize = (event: React.PointerEvent<HTMLDivElement>, final = false): void => {
    const state = resizeState.current;
    if (!state || state.pointerId !== event.pointerId) return;
    // A buttonless move is a hover, not a resize.
    if (event.buttons === 0 && !final) return;
    if (event.clientX === state.startClient.x && event.clientY === state.startClient.y) {
      applyBounds(state.startBounds);
      return;
    }
    event.preventDefault();
    event.stopPropagation();
    const deltaX = (event.clientX - state.startClient.x) / cameraStore.get().zoom;
    const deltaY = (event.clientY - state.startClient.y) / cameraStore.get().zoom;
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
    const constrained = constrainBrowserResize(raw, state.direction);
    applyBounds(snapEnabled ? snapResize(constrained, state.direction, state.snapTargets) : constrained);
  };

  const endResize = (event: React.PointerEvent<HTMLDivElement>): void => {
    const state = resizeState.current;
    if (!state || state.pointerId !== event.pointerId) return;
    event.preventDefault();
    event.stopPropagation();
    if (event.type === "pointercancel") {
      cancelResize(event);
      return;
    }
    resize(event, true);
    resizeState.current = null;
    finishGesture(state.startBounds);
  };

  const applyBounds = (next: SessionBounds): void => {
    liveBounds.current = next;
    setPosition(next.position);
    setSize(next.size);
  };

  const reconcileDeferredBounds = (): void => {
    if (dragState.current || resizeState.current || !deferredBounds.current) return;
    const next = deferredBounds.current;
    deferredBounds.current = null;
    applyBounds(next);
  };

  const finishGesture = (startBounds: SessionBounds): void => {
    if (boundsChanged(startBounds, liveBounds.current)) {
      deferredBounds.current = null;
      onBoundsChange(liveBounds.current);
    } else if (deferredBounds.current) {
      reconcileDeferredBounds();
    } else {
      onBoundsChange(liveBounds.current);
    }
  };

  const run = useCallback((action: () => Promise<unknown>): void => {
    void action().catch((error: unknown) => {
      onError(error instanceof Error ? error.message : t(locale, "browserActionFailed"));
    });
  }, [locale, onError]);

  useEffect(() => {
    const dispatch = (action: BrowserTabAction): void => run(() => window.canvasTTY.browser.tabAction(action));
    const unsubscribe = remote ? undefined : window.canvasTTY.browser.onTabShortcut(dispatch);
    const keyDown = (event: KeyboardEvent): void => {
      const target = event.target;
      const inCard = target instanceof Element && target.closest(".browser-card");
      if (!inCard && !(focused && visible && target === document.body)) return;
      const action = browserTabShortcut({
        code: event.code, meta: event.metaKey, control: event.ctrlKey, shift: event.shiftKey, alt: event.altKey
      }, window.canvasTTY.window.isMacOS);
      if (!action) return;
      event.preventDefault();
      event.stopImmediatePropagation();
      if (!event.repeat) dispatch(action);
    };
    window.addEventListener("keydown", keyDown, true);
    return () => {
      unsubscribe?.();
      window.removeEventListener("keydown", keyDown, true);
    };
  }, [focused, visible, remote, run]);

  const submitAddress = (event: React.FormEvent<HTMLFormElement>): void => {
    event.preventDefault();
    if (!activeTab) return;
    run(() => window.canvasTTY.browser.navigate(activeTab.id, address));
    addressFocused.current = false;
    (event.currentTarget.elements.namedItem("address") as HTMLInputElement | null)?.blur();
  };

  const closeAllTabs = (): void => {
    run(async () => {
      await window.canvasTTY.browser.closeAllTabs();
      setPanel(null);
    });
  };

  const answerDialog = (accept: boolean): void => {
    const dialog = browser.pendingDialog;
    if (!dialog) return;
    run(async () => {
      const result = await window.canvasTTY.browser.execute({
        type: "browser_handle_dialog",
        requestId: crypto.randomUUID(),
        tabId: dialog.tabId,
        accept,
        promptText: dialog.type === "prompt" ? dialogPrompt : undefined
      });
      if (!result.ok) throw new Error(result.error?.message ?? t(locale, "browserActionFailed"));
    });
  };

  const activateSummary = (event: React.MouseEvent<HTMLButtonElement>): void => {
    event.stopPropagation();
    onSelect();
    if (shouldActivateCanvasFromClick(focusActivation, 1)) onActivate();
  };

  const activateSummaryDouble = (event: React.MouseEvent<HTMLButtonElement>): void => {
    event.stopPropagation();
    if (shouldActivateCanvasFromClick(focusActivation, 2)) onActivate();
  };

  const activateCard = (event: React.MouseEvent<HTMLElement>): void => {
    if (isBrowserCardControl(event.target)) return;
    if (shouldActivateCanvasFromClick(focusActivation, 1)) onActivate();
  };

  const activateCardDouble = (event: React.MouseEvent<HTMLElement>): void => {
    if (isBrowserCardControl(event.target)) return;
    if (shouldActivateCanvasFromClick(focusActivation, 2)) onActivate();
  };

  return (
    <article
      className={`browser-card ${summaryMode ? "browser-card--summary" : ""} ${selected || groupSelected ? "browser-card--selected" : ""}`}
      data-interactive="true"
      data-canvas-layer-id="browser"
      data-canvas-widget-id={browserCanvasWidgetId}
      data-canvas-widget-focusable="true"
      data-canvas-zoom-surface="application"
      data-wheel-owner={summaryMode ? undefined : "local"}
      data-browser-canvas-wheel-owner={surface !== "native" || coveredByPendingHud || freezeFrameVisible ? "canvas" : undefined}
      tabIndex={-1}
      onPointerDownCapture={() => {
        onWidgetFocus();
        onSelect();
      }}
      onPointerEnter={() => onWidgetHoverChange(true)}
      onPointerLeave={() => onWidgetHoverChange(false)}
      onClick={activateCard}
      onDoubleClick={activateCardDouble}
      style={{
        width: size.width,
        height: size.height,
        zIndex: stackIndex,
        transform: `translate(${position.x}px, ${position.y}px)`,
        "--summary-scale": summaryScale,
        "--summary-content-width": `${Math.max(0, (size.width - 48) / summaryScale)}px`
      } as React.CSSProperties}
    >
      <header
        className="browser-card__header"
        onPointerDown={startDrag}
        onPointerMove={drag}
        onPointerUp={endDrag}
        onPointerCancel={endDrag}
        onLostPointerCapture={cancelDrag}
      >
        <span className="browser-card__title">
          <UiIcon name="browser" size="1.69em" />
          <span>
            <strong>{t(locale, "browser")}</strong>
            <small title={activeTab?.title}>{activeTab?.title || t(locale, "newTab")}</small>
          </span>
        </span>
        <button className="browser-card__hide" type="button" onClick={onClose} title={t(locale, "hideBrowser")} aria-label={t(locale, "hideBrowser")}>
          <UiIcon name="close" size="1.23em" />
        </button>
      </header>

      <div className="browser-card__tabs">
        <div className="browser-card__tab-list" role="tablist" aria-label={t(locale, "browserTabs")}>
          {browser.tabs.map((tab) => (
            <div
              className={`browser-card__tab ${tab.id === browser.activeTabId ? "browser-card__tab--active" : ""}`}
              key={tab.id}
              role="presentation"
            >
              <button
                className="browser-card__tab-select"
                type="button"
                role="tab"
                aria-selected={tab.id === browser.activeTabId}
                onClick={() => run(() => window.canvasTTY.browser.selectTab(tab.id))}
                title={tab.title}
              >
                <TabFavicon tab={tab} />
                <span className="browser-card__tab-title">{tab.title || t(locale, "newTab")}</span>
                {tab.lifecycle && (
                  <span className={`browser-card__tab-state browser-card__tab-state--${tab.lifecycle}`}>
                    {t(locale, tab.lifecycle === "paused" ? "browserTabPaused" : "browserTabSleeping")}
                  </span>
                )}
                {showAgentPresence && <AgentBadges agents={tab.agents} locale={locale} compact />}
              </button>
              <button
                className="browser-card__tab-close"
                type="button"
                onClick={() => run(() => window.canvasTTY.browser.closeTab(tab.id))}
                title={t(locale, "closeTab")}
                aria-label={t(locale, "closeTab")}
              >
                <UiIcon name="close" size={12} />
              </button>
            </div>
          ))}
        </div>
        <button
          className="browser-card__new-tab"
          type="button"
          onClick={() => run(() => window.canvasTTY.browser.newTab())}
          title={t(locale, "newTab")}
          aria-label={t(locale, "newTab")}
        >
          <UiIcon name="plus" size={16} />
        </button>
        <button
          className="browser-card__close-all"
          type="button"
          disabled={browser.tabs.length === 0}
          onClick={() => setPanel((current) => current === "close-all" ? null : "close-all")}
        >
          {t(locale, "closeAllTabsShort")}
        </button>
      </div>

      <nav className="browser-card__navigation" aria-label={t(locale, "browserNavigation")}>
        <button className="browser-card__back" type="button" disabled={!activeTab?.canGoBack} onClick={() => activeTab && run(() => window.canvasTTY.browser.back(activeTab.id))} title={t(locale, "back")}>
          <UiIcon name="arrow" size={16} />
        </button>
        <button type="button" disabled={!activeTab?.canGoForward} onClick={() => activeTab && run(() => window.canvasTTY.browser.forward(activeTab.id))} title={t(locale, "forward")}>
          <UiIcon name="arrow" size={16} />
        </button>
        <button type="button" disabled={!activeTab} onClick={() => activeTab && run(() => window.canvasTTY.browser.reload(activeTab.id))} title={t(locale, "reload")}>
          <UiIcon name={activeTab?.loading ? "working" : "reload"} size={16} />
        </button>
        <form onSubmit={submitAddress}>
          <input
            name="address"
            value={address}
            onChange={(event) => setAddress(event.target.value)}
            onFocus={() => { addressFocused.current = true; }}
            onBlur={() => { addressFocused.current = false; }}
            placeholder={t(locale, "browserAddress")}
            aria-label={t(locale, "browserAddress")}
          />
        </form>
        {showAgentPresence && <AgentBadges agents={browser.agents} locale={locale} />}
        <button
          className={`browser-card__downloads ${activeDownloadCount > 0 ? "browser-card__downloads--active" : ""}`}
          type="button"
          onClick={() => setPanel((current) => current === "downloads" ? null : "downloads")}
          title={t(locale, "browserDownloads")}
          aria-label={`${t(locale, "browserDownloads")}: ${recentDownloads.length}`}
        >
          <UiIcon name="download" size={16} />
          {recentDownloads.length > 0 && <span className="browser-card__download-count">{activeDownloadCount || recentDownloads.length}</span>}
        </button>
      </nav>

      <div
        ref={viewport}
        className="browser-card__viewport"
        data-browser-page-presentation={!remote ? presentation.kind : undefined}
        data-browser-canvas-wheel-owner={freezeFrameVisible ? "canvas" : undefined}
      >
        {remote && activeTab && <DuoRemoteBrowser tabId={activeTab.id} visible={visible && !summaryMode} locale={locale} />}
        {!remote && freezeFrameDataUrl && (
          <img
            className="browser-card__freeze-frame"
            src={freezeFrameDataUrl}
            alt=""
            aria-hidden="true"
            draggable={false}
          />
        )}
        {!remote && !composition.cardOcclusion && !freezeFrameDataUrl && sleepPreview && (
          <img
            className="browser-card__freeze-frame browser-card__sleep-preview"
            src={sleepPreview}
            alt=""
            aria-hidden="true"
            draggable={false}
          />
        )}
      </div>

      {!activeTab && (
        <div className="browser-card__page-state">
          <UiIcon name="browser" size={36} />
          <strong>{t(locale, "browserNoTabs")}</strong>
          <button type="button" onClick={() => run(() => window.canvasTTY.browser.newTab())}>{t(locale, "newTab")}</button>
        </div>
      )}

      {pageUnavailable && activeTab && (
        <div className="browser-card__page-state browser-card__page-state--error">
          <UiIcon name="error" size={34} />
          <strong>{t(locale, "browserTabCrashed")}</strong>
          <small>{activeTab.crashState ?? t(locale, "browserActionFailed")}</small>
          <button className="button-with-icon" type="button" onClick={() => run(() => window.canvasTTY.browser.reload(activeTab.id))}><UiIcon name="reload" size={15} />{t(locale, "reload")}</button>
        </div>
      )}

      <button
        className="browser-card__summary"
        type="button"
        onClick={activateSummary}
        onDoubleClick={activateSummaryDouble}
        data-focus-activation={focusActivation}
        data-browser-canvas-wheel-owner="canvas"
        aria-label={t(locale, "browser")}
      >
        <span className="browser-card__summary-content">
          <TabFavicon tab={activeTab} large />
          <strong>{activeTab?.title || t(locale, "browser")}</strong>
          <small>{activeTab?.url || t(locale, "newTab")}</small>
          {showAgentPresence && <AgentBadges agents={activeAgents} locale={locale} />}
        </span>
      </button>

      {summaryMode && showAgentPresence && (
        <AgentCursorLayer agents={activeAgents} width={size.width} height={size.height - 54 * uiScale} />
      )}

      {panel === "downloads" && (
        <section className="browser-card__popover browser-card__download-panel" data-browser-action="true" data-wheel-owner="local" data-canvas-wheel-priority="local">
          <header>
            <strong>{t(locale, "browserDownloads")}</strong>
            <button type="button" onClick={() => setPanel(null)} aria-label={t(locale, "close")}><UiIcon name="close" size={14} /></button>
          </header>
          {recentDownloads.length === 0 ? (
            <p>{t(locale, "browserNoDownloads")}</p>
          ) : recentDownloads.slice(0, 6).map((download) => (
            <DownloadRow download={download} locale={locale} key={download.id} />
          ))}
        </section>
      )}

      {panel === "close-all" && (
        <section className="browser-card__popover browser-card__confirm" data-browser-action="true" role="alertdialog" aria-label={t(locale, "closeAllTabs")}>
          <strong>{t(locale, "closeAllTabsQuestion")}</strong>
          <p>{t(locale, "closeAllTabsDescription")}</p>
          <div>
            <button type="button" onClick={() => setPanel(null)}>{t(locale, "cancel")}</button>
            <button className="browser-card__danger-action" type="button" onClick={closeAllTabs}>{t(locale, "closeAllTabs")}</button>
          </div>
        </section>
      )}

      {browser.pendingDialog && (
        <section className="browser-card__dialog" data-browser-action="true" role="dialog" aria-modal="true" aria-label={t(locale, "browserSiteDialog")}>
          <span>{t(locale, "browserSiteDialog")}</span>
          <strong>{browser.pendingDialog.message}</strong>
          {browser.pendingDialog.type === "prompt" && (
            <input value={dialogPrompt} onChange={(event) => setDialogPrompt(event.target.value)} aria-label={t(locale, "browserSiteReply")} />
          )}
          <div>
            {browser.pendingDialog.type !== "alert" && <button type="button" onClick={() => answerDialog(false)}>{t(locale, "cancel")}</button>}
            <button className="browser-card__dialog-primary" type="button" onClick={() => answerDialog(true)}>{t(locale, "browserContinue")}</button>
          </div>
        </section>
      )}

      {RESIZE_DIRECTIONS.map((direction) => (
        <div
          key={direction}
          className={`terminal-card__resize-handle terminal-card__resize-handle--${direction}`}
          aria-hidden="true"
          onPointerDown={(event) => startResize(event, direction)}
          onPointerMove={resize}
          onPointerUp={endResize}
          onPointerCancel={endResize}
          onLostPointerCapture={cancelResize}
        />
      ))}
    </article>
  );
}

function TabFavicon({ tab, large = false }: { tab: BrowserTabSnapshot | null; large?: boolean }): React.JSX.Element {
  const source = safeFavicon(tab?.favicon ?? null);
  const failedTab = tab?.status === "error" || tab?.status === "crashed";
  const [failed, setFailed] = useState(false);
  useEffect(() => setFailed(false), [source]);

  return (
    <span className={`browser-card__favicon ${large ? "browser-card__favicon--large" : ""} ${tab?.loading ? "browser-card__favicon--loading" : ""} ${failedTab ? "browser-card__favicon--error" : ""}`}>
      {source && !failed
        ? <img src={source} alt="" onError={() => setFailed(true)} />
        : <UiIcon name={failedTab ? "error" : "browser"} size={large ? 30 : 14} />}
    </span>
  );
}

function AgentBadges({
  agents,
  locale,
  compact = false
}: {
  agents: AgentPresenceSnapshot[];
  locale: LocaleId;
  compact?: boolean;
}): React.JSX.Element | null {
  if (agents.length === 0) return null;
  const visibleAgents = agents.slice(0, compact ? 3 : 4);
  return (
    <span className={`browser-card__agents ${compact ? "browser-card__agents--compact" : ""}`} aria-label={`${t(locale, "browserAgents")}: ${agents.length}`}>
      {visibleAgents.map((agent) => (
        <span
          className={`browser-card__agent ${agent.connectionState === "stale" ? "browser-card__agent--stale" : ""}`}
          style={{ "--agent-color": agentColor(agent) } as React.CSSProperties}
          title={`${agent.label || agent.provider}: ${t(locale, agent.connectionState === "stale" ? "browserAgentStale" : "browserAgentConnected")}`}
          key={agent.connectionId}
        >
          <span className="browser-card__cursor-glyph" aria-hidden="true" />
          {!compact && <strong>{agent.label || agent.provider}</strong>}
        </span>
      ))}
      {agents.length > visibleAgents.length && <span className="browser-card__agent-more">+{agents.length - visibleAgents.length}</span>}
    </span>
  );
}

function AgentCursorLayer({
  agents,
  width,
  height
}: {
  agents: AgentPresenceSnapshot[];
  width: number;
  height: number;
}): React.JSX.Element | null {
  const visibleAgents = agents.filter((agent) => agent.cursor.updatedAt > 0);
  if (visibleAgents.length === 0) return null;
  return (
    <div className="browser-card__cursor-layer" aria-hidden="true">
      {visibleAgents.map((agent) => (
        <span
          className={`browser-card__live-cursor ${agent.connectionState === "stale" ? "browser-card__live-cursor--stale" : ""}`}
          style={{
            left: clamp(agent.cursor.x, 8, Math.max(8, width - 18)),
            top: clamp(agent.cursor.y, 8, Math.max(8, height - 18)),
            "--agent-color": agentColor(agent)
          } as React.CSSProperties}
          key={agent.connectionId}
        >
          <span />
        </span>
      ))}
    </div>
  );
}

function DownloadRow({ download, locale }: { download: BrowserDownloadSnapshot; locale: LocaleId }): React.JSX.Element {
  const percent = download.totalBytes > 0
    ? Math.min(100, Math.round(download.receivedBytes / download.totalBytes * 100))
    : null;
  return (
    <div className="browser-card__download-row">
      <span><UiIcon name="download" size={14} /></span>
      <span>
        <strong title={download.fileName}>{download.fileName}</strong>
        <small>{downloadStatusLabel(locale, download.status)}{percent === null ? "" : `, ${percent}%`}</small>
      </span>
      {download.status === "progressing" && percent !== null && <i style={{ "--download-progress": `${percent}%` } as React.CSSProperties} />}
    </div>
  );
}

function downloadStatusLabel(locale: LocaleId, status: BrowserDownloadSnapshot["status"]): string {
  const keys = {
    pending: "browserDownloadPending",
    progressing: "browserDownloadProgressing",
    completed: "browserDownloadCompleted",
    canceled: "browserDownloadCanceled",
    interrupted: "browserDownloadInterrupted"
  } as const;
  return t(locale, keys[status]);
}

function safeFavicon(value: string | null): string | null {
  if (!value) return null;
  return value.startsWith("data:image/") || value.startsWith("blob:") ? value : null;
}

function mergeAgents(...groups: AgentPresenceSnapshot[][]): AgentPresenceSnapshot[] {
  const agents = new Map<string, AgentPresenceSnapshot>();
  for (const group of groups) {
    for (const agent of group) agents.set(agent.connectionId, agent);
  }
  return [...agents.values()].sort((left, right) => left.connectedAt - right.connectedAt);
}

function agentColor(agent: AgentPresenceSnapshot): string {
  return BROWSER_PROVIDER_COLORS[agent.provider];
}

function isBrowserCardControl(target: EventTarget | null): boolean {
  return target instanceof Element
    && target.closest("button, input, form, [data-browser-action]") !== null;
}

function constrainBrowserResize(bounds: SessionBounds, direction: ResizeDirection): SessionBounds {
  const right = bounds.position.x + bounds.size.width;
  const bottom = bounds.position.y + bounds.size.height;
  const width = clamp(bounds.size.width, 620, 1_600);
  const height = clamp(bounds.size.height, 420, 1_100);
  return {
    position: {
      x: direction.includes("w") ? right - width : bounds.position.x,
      y: direction.includes("n") ? bottom - height : bounds.position.y
    },
    size: { width, height }
  };
}

function clamp(value: number, min: number, max: number): number {
  return Math.min(max, Math.max(min, value));
}
