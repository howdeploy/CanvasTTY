import { useEffect, useRef, useState } from "react";
import type { CameraStore } from "./cameraStore";
import type { CanvasRegion, Point, SessionBounds } from "../../../../shared/contracts";
import { constrainCanvasRegionBounds, snapCanvasRegionBounds } from "./canvasRegions";
import { snapMove, type ResizeDirection } from "./snap";
import { boundsChanged } from "./canvasSelectionGesture";

interface CanvasRegionCardProps {
  region: CanvasRegion;
  /** The canvas camera: drags read its zoom when they move; rendering subscribes to what it needs. */
  camera: CameraStore;
  snapEnabled: boolean;
  snapTargets: readonly SessionBounds[];
  onBoundsChange(id: string, bounds: SessionBounds, interaction: "move" | "resize"): void;
  onMovePreview(id: string, bounds: SessionBounds | null): void;
}

interface DragState {
  pointerId: number;
  startClient: Point;
  startBounds: SessionBounds;
}

interface ResizeState extends DragState {
  direction: ResizeDirection;
}

const RESIZE_DIRECTIONS: ResizeDirection[] = ["n", "ne", "e", "se", "s", "sw", "w", "nw"];

export function CanvasRegionCard({
  region,
  camera,
  snapEnabled,
  snapTargets,
  onBoundsChange,
  onMovePreview
}: CanvasRegionCardProps): React.JSX.Element {
  const initialBounds = { position: region.position, size: region.size };
  const [bounds, setBounds] = useState<SessionBounds>(initialBounds);
  const liveBounds = useRef(initialBounds);
  const dragState = useRef<DragState | null>(null);
  const resizeState = useRef<ResizeState | null>(null);
  const deferredBounds = useRef<SessionBounds | null>(null);

  useEffect(() => {
    const next = { position: region.position, size: region.size };
    if (dragState.current || resizeState.current) {
      deferredBounds.current = next;
      return;
    }
    deferredBounds.current = null;
    liveBounds.current = next;
    setBounds(next);
  }, [region.position, region.size]);

  const applyBounds = (next: SessionBounds): void => {
    liveBounds.current = next;
    setBounds(next);
  };

  const reconcileDeferredBounds = (): void => {
    if (dragState.current || resizeState.current || !deferredBounds.current) return;
    const next = deferredBounds.current;
    deferredBounds.current = null;
    applyBounds(next);
  };

  const finishGesture = (startBounds: SessionBounds, interaction: "move" | "resize"): void => {
    if (boundsChanged(startBounds, liveBounds.current)) {
      deferredBounds.current = null;
      onBoundsChange(region.id, liveBounds.current, interaction);
    } else if (deferredBounds.current) {
      reconcileDeferredBounds();
    } else {
      onBoundsChange(region.id, liveBounds.current, interaction);
    }
  };

  const startDrag = (event: React.PointerEvent<HTMLButtonElement>): void => {
    if (event.button !== 0) return;
    event.preventDefault();
    event.stopPropagation();
    try { event.currentTarget.setPointerCapture(event.pointerId); } catch {}
    dragState.current = {
      pointerId: event.pointerId,
      startClient: { x: event.clientX, y: event.clientY },
      startBounds: liveBounds.current
    };
    onMovePreview(region.id, liveBounds.current);
  };

  const drag = (event: React.PointerEvent<HTMLButtonElement>, final = false): void => {
    const state = dragState.current;
    if (!state || state.pointerId !== event.pointerId) return;
    // A buttonless move is a hover, not a drag.
    if (event.buttons === 0 && !final) return;
    const rawPosition = {
      x: state.startBounds.position.x + (event.clientX - state.startClient.x) / camera.get().zoom,
      y: state.startBounds.position.y + (event.clientY - state.startClient.y) / camera.get().zoom
    };
    const next = {
      position: snapEnabled ? snapMove(rawPosition, state.startBounds.size, snapTargets) : rawPosition,
      size: state.startBounds.size
    };
    applyBounds(next);
    onMovePreview(region.id, next);
  };

  const endDrag = (event: React.PointerEvent<HTMLButtonElement>): void => {
    const state = dragState.current;
    if (!state || state.pointerId !== event.pointerId) return;
    event.preventDefault();
    event.stopPropagation();
    drag(event, true);
    dragState.current = null;
    finishGesture(state.startBounds, "move");
    onMovePreview(region.id, null);
  };

  // If capture is lost or pointercancel fires after the region already moved, commit the
  // last valid live bounds instead of snapping the region and its cards back.
  const cancelDrag = (event: React.PointerEvent<HTMLButtonElement>): void => {
    const state = dragState.current;
    if (!state || state.pointerId !== event.pointerId) return;
    dragState.current = null;
    if (boundsChanged(state.startBounds, liveBounds.current)) {
      deferredBounds.current = null;
      onBoundsChange(region.id, liveBounds.current, "move");
    } else {
      reconcileDeferredBounds();
    }
    onMovePreview(region.id, null);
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
      startBounds: liveBounds.current
    };
  };

  const resize = (event: React.PointerEvent<HTMLDivElement>, final = false): void => {
    const state = resizeState.current;
    if (!state || state.pointerId !== event.pointerId) return;
    // A buttonless move is a hover, not a resize.
    if (event.buttons === 0 && !final) return;
    event.preventDefault();
    event.stopPropagation();
    const deltaX = (event.clientX - state.startClient.x) / camera.get().zoom;
    const deltaY = (event.clientY - state.startClient.y) / camera.get().zoom;
    const raw = constrainCanvasRegionBounds({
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
    }, state.direction);
    applyBounds(snapEnabled ? snapCanvasRegionBounds(raw, state.direction, snapTargets) : raw);
  };

  const endResize = (event: React.PointerEvent<HTMLDivElement>): void => {
    const state = resizeState.current;
    if (!state || state.pointerId !== event.pointerId) return;
    event.preventDefault();
    event.stopPropagation();
    resize(event, true);
    resizeState.current = null;
    finishGesture(state.startBounds, "resize");
  };

  // Commit the last valid live size if pointer capture is lost or cancelled after resizing.
  const cancelResize = (event: React.PointerEvent<HTMLDivElement>): void => {
    const state = resizeState.current;
    if (!state || state.pointerId !== event.pointerId) return;
    resizeState.current = null;
    if (boundsChanged(state.startBounds, liveBounds.current)) {
      deferredBounds.current = null;
      onBoundsChange(region.id, liveBounds.current, "resize");
      return;
    }
    reconcileDeferredBounds();
  };

  return (
    <article
      className="canvas-region"
      data-canvas-region-id={region.id}
      style={{
        width: bounds.size.width,
        height: bounds.size.height,
        transform: `translate(${bounds.position.x}px, ${bounds.position.y}px)`,
        "--canvas-region-color": region.color
      } as React.CSSProperties}
    >
      <button
        className="canvas-region__title"
        type="button"
        data-interactive="true"
        onPointerDown={startDrag}
        onPointerMove={drag}
        onPointerUp={endDrag}
        onPointerCancel={cancelDrag}
        onLostPointerCapture={cancelDrag}
      >{region.title}</button>
      {RESIZE_DIRECTIONS.map((direction) => (
        <div
          key={direction}
          className={`canvas-region__resize-handle canvas-region__resize-handle--${direction}`}
          data-interactive="true"
          aria-hidden="true"
          onPointerDown={(event) => startResize(event, direction)}
          onPointerMove={resize}
          onPointerUp={endResize}
          onPointerCancel={cancelResize}
          onLostPointerCapture={cancelResize}
        />
      ))}
    </article>
  );
}
