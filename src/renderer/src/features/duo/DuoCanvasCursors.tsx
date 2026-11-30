import { useEffect, useRef } from "react";
import type { CameraStore } from "../workspace/cameraStore";
import { useCameraSelector } from "../workspace/cameraStore";
import { duoWorkspace, useDuoWorkspace } from "./duoWorkspaceRuntime";
import { DuoCursorMark } from "./DuoCursorMark";
import type { DuoCursorDesign } from "../../../../shared/canvasDuo";
import type { LocaleId } from "../../../../shared/contracts";

function setCursorPoint(element: HTMLSpanElement, x: number, y: number): void {
  element.style.setProperty("--duo-cursor-x", `${x}px`);
  element.style.setProperty("--duo-cursor-y", `${y}px`);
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
  const position = useCameraSelector(camera, value => value);
  const activeRole = view.reply?.state.role;
  const duoActive = Boolean(activeRole && activeRole !== "idle");

  useEffect(() => {
    if (!duoActive) return;
    let last = 0, pending = false, disposed = false;
    let timer: ReturnType<typeof setTimeout> | undefined;
    let latest: { x: number; y: number; workspaceId?: string } | undefined;

    const hideLocalCursor = (): void => {
      const mark = localMark.current;
      if (!mark) return;
      mark.hidden = true;
      mark.removeAttribute("data-pressed");
    };

    const isInsideCanvas = (event: PointerEvent): boolean => {
      if (!localEnabled || event.pointerType !== "mouse") return false;
      const target = event.target;
      if (!(target instanceof Element)) return false;
      if (target.closest("iframe, dialog, [role=dialog], .titlebar, .duo-info-banner")) return false;
      return Boolean(target.closest(".workspace"));
    };

    const updateLocalCursor = (event: PointerEvent): void => {
      const mark = localMark.current;
      if (!mark) return;
      if (!isInsideCanvas(event)) {
        hideLocalCursor();
        return;
      }
      setCursorPoint(mark, event.clientX, event.clientY);
      if (event.buttons > 0) mark.setAttribute("data-pressed", "true");
      else mark.removeAttribute("data-pressed");
      mark.hidden = false;
    };

    const handlePointerDown = (event: PointerEvent): void => {
      const mark = localMark.current;
      if (!mark) return;
      if (!isInsideCanvas(event)) {
        hideLocalCursor();
        return;
      }
      setCursorPoint(mark, event.clientX, event.clientY);
      mark.setAttribute("data-pressed", "true");
      mark.hidden = false;
    };

    const handlePointerUp = (event: PointerEvent): void => {
      const mark = localMark.current;
      if (!mark) return;
      mark.removeAttribute("data-pressed");
      if (isInsideCanvas(event)) {
        setCursorPoint(mark, event.clientX, event.clientY);
        mark.hidden = false;
      }
    };

    function flush() {
      if (disposed || pending || timer || !latest) return;
      const wait = 130 - (performance.now() - last);
      if (wait > 0) { timer = setTimeout(() => { timer = undefined; flush(); }, wait); return; }
      const point = latest;
      latest = undefined;
      const state = duoWorkspace.get();
      if (!state.connected || state.reply?.state.workspaceId !== point.workspaceId) return;
      pending = true;
      last = performance.now();
      void duoWorkspace.command({ action: "cursor", cardId: "canvas", x: point.x, y: point.y, design, nickname })
        .catch(() => {}).finally(() => { pending = false; flush(); });
    }

    const move = (event: PointerEvent): void => {
      updateLocalCursor(event);
      const current = duoWorkspace.get();
      if (!current.connected) return;
      if (current.reply?.state.documentSync) {
        const element = document.querySelector(".workspace");
        if (!element || !(event.target instanceof Node) || !element.contains(event.target)) return;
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

    window.addEventListener("pointermove", move, { passive: true });
    window.addEventListener("pointerover", updateLocalCursor, true);
    window.addEventListener("pointerdown", handlePointerDown, true);
    window.addEventListener("pointerup", handlePointerUp, true);
    window.addEventListener("pointercancel", hideLocalCursor, true);
    document.addEventListener("mouseleave", hideLocalCursor);
    window.addEventListener("blur", hideLocalCursor);
    return () => {
      disposed = true;
      clearTimeout(timer);
      window.removeEventListener("pointermove", move);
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
  const self = view.reply?.snapshot?.cursors.find(c => c.author === author);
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
      {view.connected && view.reply?.snapshot?.cursors
        .filter(c => c.author !== author && Date.now() - c.at < 5000)
        .map(cursor => {
          const card = view.reply?.snapshot?.cards.find(c => c.id === cursor.cardId);
          if (!card && cursor.cardId !== "canvas") return null;
          const x = card ? card.position.x + cursor.x * card.size.width : cursor.x;
          const y = card ? card.position.y + cursor.y * card.size.height : cursor.y;
          return (
            <span
              className="duo-canvas-cursor"
              key={cursor.author}
              ref={element => {
                if (element) setCursorPoint(element, position.x + x * position.zoom, position.y + y * position.zoom);
              }}
            >
              <DuoCursorMark design={cursor.design} author={cursor.author} nickname={cursor.nickname} locale={locale} />
            </span>
          );
        })}
    </>
  );
}
