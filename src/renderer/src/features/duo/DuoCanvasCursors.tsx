import { useCallback, useEffect, useMemo, useRef } from "react";
import type { CameraStore } from "../workspace/cameraStore";
import { duoWorkspace, useDuoWorkspace } from "./duoWorkspaceRuntime";
import { DuoCursorMark } from "./DuoCursorMark";
import type { DuoCursorDesign } from "../../../../shared/canvasDuo";
import type { LocaleId } from "../../../../shared/contracts";

type DuoCursorMode =
  | "default"
  | "ew-resize"
  | "ns-resize"
  | "nwse-resize"
  | "nesw-resize"
  | "text";

function setCursorPoint(element: HTMLSpanElement, x: number, y: number): void {
  element.style.setProperty("--duo-cursor-x", `${x}px`);
  element.style.setProperty("--duo-cursor-y", `${y}px`);
}

function setCursorMode(element: HTMLSpanElement, mode: DuoCursorMode): void {
  if (element.dataset.cursorMode !== mode) {
    element.dataset.cursorMode = mode;
  }
}

function detectResizeMode(element: Element): DuoCursorMode | null {
  const handle = element.closest("[class*='resize-handle'], [class*='__resize']");
  if (!handle) return null;
  const cls = handle.className;
  const direction = typeof cls === "string" ? /resize(?:-handle)?--(ne|nw|se|sw|n|e|s|w)(?!\S)/.exec(cls)?.[1] : undefined;
  if (direction === "e" || direction === "w") return "ew-resize";
  if (direction === "n" || direction === "s") return "ns-resize";
  if (direction === "ne" || direction === "sw") return "nesw-resize";
  return "nwse-resize";
}

function detectCursorMode(target: EventTarget | null): DuoCursorMode {
  if (!(target instanceof Element)) return "default";
  const resize = detectResizeMode(target);
  if (resize) return resize;
  if (target.closest(".workspace")?.classList.contains("workspace--panning")) return "default";
  if (target.closest("input, textarea, [contenteditable='true'], .xterm-screen, .ghostty-terminal")) {
    return "text";
  }
  return "default";
}

/** Local system-cursor replacement in Duo mode + remote peer cursors on the canvas. */
export function DuoCanvasCursors({ camera, design, nickname, locale, localEnabled = true }: {
  camera: CameraStore;
  design?: DuoCursorDesign;
  nickname?: string;
  locale: LocaleId;
  localEnabled?: boolean;
}): React.JSX.Element {
  const view = useDuoWorkspace();
  const localMark = useRef<HTMLSpanElement>(null);
  const activeRole = view.reply?.state.role;
  const duoActive = Boolean(activeRole && activeRole !== "idle");

  useEffect(() => {
    if (!duoActive) return;
    let last = 0, pending = false, disposed = false;
    let timer: ReturnType<typeof setTimeout> | undefined;
    let latest: { x: number; y: number; workspaceId?: string } | undefined;
    let lastSent: { x: number; y: number } | undefined;
    let pointerTrackingActive = false;
    let lockedMode: DuoCursorMode | null = null;

    const hideLocalCursor = (): void => {
      pointerTrackingActive = false;
      lockedMode = null;
      const mark = localMark.current;
      if (!mark) return;
      mark.hidden = true;
      mark.removeAttribute("data-pressed");
      setCursorMode(mark, "default");
    };

    const isInsideCanvas = (event: PointerEvent): boolean => {
      if (!localEnabled || event.pointerType === "touch") return false;
      const target = event.target;
      if (!(target instanceof Element)) return false;
      if (target.closest("iframe, dialog, [role=dialog], .titlebar, .duo-info-banner, .duo-panel, .duo-backdrop, .duo-chat")) return false;
      return Boolean(target.closest(".workspace"));
    };

    const updateLocalCursor = (event: PointerEvent): void => {
      const mark = localMark.current;
      if (!mark) return;
      const pressed = event.buttons > 0;
      if (!pressed) {
        pointerTrackingActive = false;
        lockedMode = null;
      }
      if (!isInsideCanvas(event) && !(pressed && pointerTrackingActive)) {
        hideLocalCursor();
        return;
      }
      setCursorPoint(mark, event.clientX, event.clientY);
      if (pressed) mark.setAttribute("data-pressed", "true");
      else mark.removeAttribute("data-pressed");
      const mode = lockedMode ?? detectCursorMode(event.target);
      setCursorMode(mark, mode);
      mark.hidden = false;
    };

    const handlePointerDown = (event: PointerEvent): void => {
      const mark = localMark.current;
      if (!mark) return;
      if (!isInsideCanvas(event)) {
        hideLocalCursor();
        return;
      }
      pointerTrackingActive = true;
      // Keep one cursor for the whole drag: a resize stays a resize, a move or pan stays the plain cursor.
      lockedMode = event.button === 1 ? "default" : detectCursorMode(event.target);
      setCursorPoint(mark, event.clientX, event.clientY);
      mark.setAttribute("data-pressed", "true");
      setCursorMode(mark, lockedMode);
      mark.hidden = false;
    };

    const handlePointerUp = (event: PointerEvent): void => {
      pointerTrackingActive = false;
      lockedMode = null;
      const mark = localMark.current;
      if (!mark) return;
      mark.removeAttribute("data-pressed");
      if (isInsideCanvas(event)) {
        setCursorPoint(mark, event.clientX, event.clientY);
        setCursorMode(mark, detectCursorMode(event.target));
        mark.hidden = false;
      } else {
        hideLocalCursor();
      }
    };

    function flush() {
      if (disposed || pending || timer || !latest) return;
      const wait = 75 - (performance.now() - last);
      if (wait > 0) { timer = setTimeout(() => { timer = undefined; flush(); }, wait); return; }
      const point = latest;
      latest = undefined;
      if (lastSent && Math.hypot(point.x - lastSent.x, point.y - lastSent.y) < 2) return;
      const state = duoWorkspace.get();
      if (!state.connected || state.reply?.state.workspaceId !== point.workspaceId) return;
      pending = true;
      last = performance.now();
      lastSent = { x: point.x, y: point.y };
      void duoWorkspace.command({ action: "cursor", cardId: "canvas", x: point.x, y: point.y, design, nickname })
        .catch(() => {}).finally(() => { pending = false; flush(); });
    }

    const move = (event: PointerEvent): void => {
      updateLocalCursor(event);
      const current = duoWorkspace.get();
      if (!current.connected) return;
      if (current.reply?.state.documentSync) {
        const element = document.querySelector(".workspace");
        if (!element || element.classList.contains("workspace--panning")) return;
        const inWorkspace = (event.target instanceof Node && element.contains(event.target))
          || (event.buttons > 0 && pointerTrackingActive);
        if (!inWorkspace) return;
        const r = element.getBoundingClientRect(), c = camera.get();
        latest = { x: (event.clientX - r.left - c.x) / c.zoom, y: (event.clientY - r.top - c.y) / c.zoom, workspaceId: current.reply.state.workspaceId };
        flush();
        return;
      }
      if (performance.now() - last < 400) return;
      const target = event.target instanceof Element ? event.target.closest<HTMLElement>(".terminal-card[data-session-id]") : null;
      const cardId = target?.dataset.sessionId;
      if (!target || !cardId) return;
      const bounds = target.getBoundingClientRect();
      if (!bounds.width || !bounds.height) return;
      last = performance.now();
      void duoWorkspace.command({
        action: "cursor",
        cardId,
        x: Math.max(0, Math.min(1, (event.clientX - bounds.left) / bounds.width)),
        y: Math.max(0, Math.min(1, (event.clientY - bounds.top) / bounds.height)),
        design,
        nickname
      }).catch(() => undefined);
    };

    window.addEventListener("pointermove", move, { capture: true, passive: true });
    window.addEventListener("pointerover", updateLocalCursor, true);
    window.addEventListener("pointerdown", handlePointerDown, true);
    window.addEventListener("pointerup", handlePointerUp, true);
    window.addEventListener("pointercancel", hideLocalCursor, true);
    document.addEventListener("mouseleave", hideLocalCursor);
    window.addEventListener("blur", hideLocalCursor);
    return () => {
      disposed = true;
      clearTimeout(timer);
      window.removeEventListener("pointermove", move, { capture: true });
      window.removeEventListener("pointerover", updateLocalCursor, true);
      window.removeEventListener("pointerdown", handlePointerDown, true);
      window.removeEventListener("pointerup", handlePointerUp, true);
      window.removeEventListener("pointercancel", hideLocalCursor, true);
      document.removeEventListener("mouseleave", hideLocalCursor);
      window.removeEventListener("blur", hideLocalCursor);
      hideLocalCursor();
    };
  }, [camera, design, nickname, duoActive, localEnabled]);

  const author = activeRole === "host" ? "host" : "guest";
  const snapshotCursors = view.reply?.snapshot?.cursors;
  const snapshotCards = view.reply?.snapshot?.cards;
  const self = snapshotCursors?.find(c => c.author === author);
  const remoteCursors = useMemo(
    () => (view.connected && snapshotCursors ? snapshotCursors.filter(c => c.author !== author) : []),
    [view.connected, snapshotCursors, author]
  );
  const remoteElements = useRef(new Map<string, HTMLSpanElement>());
  const remoteMotion = useRef(new Map<string, { x: number; y: number; tx: number; ty: number }>());
  const startMotionRef = useRef<() => void>(() => undefined);

  const projectRemoteCursors = useCallback((): void => {
    const cam = camera.get();
    for (const [key, state] of remoteMotion.current) {
      const element = remoteElements.current.get(key);
      if (element) {
        setCursorPoint(element, cam.x + state.x * cam.zoom, cam.y + state.y * cam.zoom);
      }
    }
  }, [camera]);

  useEffect(() => {
    const activeAuthors = new Set<string>();
    for (const cursor of remoteCursors) {
      const card = snapshotCards?.find(c => c.id === cursor.cardId);
      if (!card && cursor.cardId !== "canvas") continue;
      const tx = card ? card.position.x + cursor.x * card.size.width : cursor.x;
      const ty = card ? card.position.y + cursor.y * card.size.height : cursor.y;
      activeAuthors.add(cursor.author);
      const existing = remoteMotion.current.get(cursor.author);
      if (!existing || Math.hypot(tx - existing.x, ty - existing.y) > 900) {
        remoteMotion.current.set(cursor.author, { x: tx, y: ty, tx, ty });
      } else {
        existing.tx = tx;
        existing.ty = ty;
      }
    }
    for (const key of remoteMotion.current.keys()) {
      if (!activeAuthors.has(key)) remoteMotion.current.delete(key);
    }
    projectRemoteCursors();
    startMotionRef.current();
  }, [remoteCursors, snapshotCards, projectRemoteCursors]);

  useEffect(() => {
    if (!duoActive) return;
    let frame = 0;
    let lastTime = performance.now();
    const tick = (now: number): void => {
      const dt = Math.min(64, Math.max(1, now - lastTime));
      lastTime = now;
      const alpha = 1 - Math.exp(-dt / 80);
      const cam = camera.get();
      let moving = false;
      for (const [key, state] of remoteMotion.current) {
        const dx = state.tx - state.x;
        const dy = state.ty - state.y;
        if (Math.hypot(dx, dy) < 0.35) {
          state.x = state.tx;
          state.y = state.ty;
        } else {
          state.x += dx * alpha;
          state.y += dy * alpha;
          moving = true;
        }
        const element = remoteElements.current.get(key);
        if (element) {
          setCursorPoint(element, cam.x + state.x * cam.zoom, cam.y + state.y * cam.zoom);
        }
      }
      if (moving) frame = requestAnimationFrame(tick);
      else frame = 0;
    };
    const start = (): void => {
      if (!frame && remoteMotion.current.size > 0) {
        lastTime = performance.now();
        frame = requestAnimationFrame(tick);
      }
    };
    startMotionRef.current = start;
    start();
    const unsubscribeCamera = camera.subscribe(projectRemoteCursors);
    return () => {
      startMotionRef.current = () => undefined;
      if (frame) cancelAnimationFrame(frame);
      unsubscribeCamera();
    };
  }, [camera, duoActive, projectRemoteCursors]);

  const bindRemoteElement = useCallback((cursorAuthor: string, element: HTMLSpanElement | null): void => {
    if (element) {
      remoteElements.current.set(cursorAuthor, element);
      const state = remoteMotion.current.get(cursorAuthor);
      if (state) {
        const cam = camera.get();
        setCursorPoint(element, cam.x + state.x * cam.zoom, cam.y + state.y * cam.zoom);
      }
    } else {
      remoteElements.current.delete(cursorAuthor);
    }
  }, [camera]);

  return (
    <>
      {duoActive && localEnabled && (
        <span className="duo-local-cursor" ref={localMark} hidden>
          <DuoCursorMark
            design={design ?? self?.design}
            author={author}
            nickname={nickname || self?.nickname}
            locale={locale}
          />
        </span>
      )}
      {remoteCursors.map(cursor => {
        const card = snapshotCards?.find(c => c.id === cursor.cardId);
        if (!card && cursor.cardId !== "canvas") return null;
        return (
          <span
            className="duo-canvas-cursor"
            key={cursor.author}
            ref={element => bindRemoteElement(cursor.author, element)}
          >
            <DuoCursorMark design={cursor.design} author={cursor.author} nickname={cursor.nickname} locale={locale} />
          </span>
        );
      })}
    </>
  );
}
