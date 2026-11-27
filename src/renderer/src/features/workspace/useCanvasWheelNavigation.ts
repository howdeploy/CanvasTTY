import { useCallback, useEffect, useRef, useState } from "react";
import type { MutableRefObject, RefObject } from "react";
import type {
  AppSettings,
  CameraState,
  CanvasNavigationMouseButton,
  Point
} from "../../../../shared/contracts";
import {
  canvasNavigationMouseButtonFromDomButton,
  canvasWheelIntent,
  isCanvasNavigationBindingActive,
  shouldCanvasOwnWheel,
  type CanvasWheelDeltas
} from "../../../../shared/canvasNavigation";
import { routeCanvasWheelEvent } from "./canvasWheelRouting";
import { bindHudInputWindows } from "./browserHudInputWindows";
import { createGestureSettle } from "./gestureSettle";
import { createRafAccumulator } from "./rafAccumulator";
import type { CanvasWidgetFocusState } from "./useCanvasWidgetFocus";

export interface CanvasWheelInput extends CanvasWheelDeltas {
  clientX: number;
  clientY: number;
  ctrlKey: boolean;
  metaKey: boolean;
}

interface ZoomStep {
  clientX: number;
  clientY: number;
  factor: number;
}

interface PendingZoom {
  base: CameraState;
  camera: CameraState;
  bounds: DOMRect | null;
}

interface UseCanvasWheelNavigationOptions {
  viewport: RefObject<HTMLDivElement | null>;
  settings: AppSettings;
  cameraRef: MutableRefObject<CameraState>;
  widgetFocusRef: RefObject<CanvasWidgetFocusState>;
  commitCamera(camera: CameraState): void;
}

export interface CanvasWheelNavigationController {
  canvasOverrideActive: boolean;
  canvasOverrideActiveRef: RefObject<boolean>;
  routeWidgetWheelToCanvas: boolean;
  /** True from the first zooming step until 160 ms of silence. */
  zooming: boolean;
  /** True from the first wheel (trackpad) pan step until 160 ms of silence. */
  wheelPanning: boolean;
  applyCanvasWheel(event: CanvasWheelInput): void;
  zoomBy(factor: number): void;
}

export function useCanvasWheelNavigation({
  viewport,
  settings,
  cameraRef,
  widgetFocusRef,
  commitCamera
}: UseCanvasWheelNavigationOptions): CanvasWheelNavigationController {
  const [wheelOverrideActive, setWheelOverrideActive] = useState(false);
  const wheelOverrideActiveRef = useRef(false);
  const [canvasOverrideActive, setCanvasOverrideActive] = useState(false);
  const canvasOverrideActiveRef = useRef(false);
  const settingsRef = useRef(settings);
  settingsRef.current = settings;
  const [zooming, setZooming] = useState(false);
  const [zoomGesture] = useState(() => createGestureSettle(setZooming));
  const markZoomGesture = zoomGesture.mark;
  // A wheel pan only translates the scene, so compositing it (app.css) moves the cached raster
  // instead of repainting every card on every frame; unlike a zoom there is no scale to go stale.
  const [wheelPanning, setWheelPanning] = useState(false);
  const [panGesture] = useState(() => createGestureSettle(setWheelPanning));

  const zoomAt = useCallback((clientX: number, clientY: number, nextZoom: number): void => {
    const camera = cameraRef.current;
    // At a zoom limit, avoid re-rasterizing the scene or introducing sub-pixel camera drift.
    if (nextZoom === camera.zoom) return;
    const bounds = viewport.current?.getBoundingClientRect();
    if (!bounds) return;
    const localX = clientX - bounds.left;
    const localY = clientY - bounds.top;
    markZoomGesture();
    commitCamera(cameraZoomedAt(camera, localX, localY, nextZoom));
  }, [cameraRef, commitCamera, markZoomGesture, viewport]);

  // Both accumulators coalesce every wheel event of a burst into one commit per animation
  // frame. A trackpad pan already batched this way; a pinch-zoom used to commit camera state
  // (and re-render every card) on each of its many events, so it now batches identically.
  const commitCameraRef = useRef(commitCamera);
  commitCameraRef.current = commitCamera;

  const [panAccumulator] = useState(() => createRafAccumulator<Point>(
    (pending, next) => ({ x: (pending?.x ?? 0) + next.x, y: (pending?.y ?? 0) + next.y }),
    (delta) => commitCameraRef.current({
      ...cameraRef.current,
      x: cameraRef.current.x - delta.x,
      y: cameraRef.current.y - delta.y
    })
  ));
  const [zoomAccumulator] = useState(() => createRafAccumulator<PendingZoom, ZoomStep>(
    (pending, step) => {
      const base = cameraRef.current;
      const current = pending?.base === base ? pending : { base, camera: base, bounds: null };
      const nextZoom = clamp(current.camera.zoom * step.factor, 0.2, 1.35);
      if (nextZoom === current.camera.zoom) return current;
      const bounds = current.bounds ?? viewport.current?.getBoundingClientRect();
      if (!bounds) return current;
      // Preserve each event's clamp and anchor, measuring once and committing once per frame.
      return {
        base,
        bounds,
        camera: cameraZoomedAt(current.camera, step.clientX - bounds.left, step.clientY - bounds.top, nextZoom)
      };
    },
    ({ base, camera }) => {
      const current = cameraRef.current;
      // A newer direct navigation action supersedes this unpainted camera snapshot.
      if (current !== base) return;
      if (camera.zoom === current.zoom && camera.x === current.x && camera.y === current.y) return;
      markZoomGesture();
      commitCameraRef.current(camera);
    }
  ));

  const flushPan = useCallback((): void => {
    panAccumulator.flush();
  }, [panAccumulator]);

  const applyCanvasWheel = useCallback((event: CanvasWheelInput): void => {
    window.canvasTTY.canvasNavigation.armOwnerWheelSequence(event.clientX, event.clientY);
    const intent = canvasWheelIntent(event, event, settingsRef.current);
    if (intent.kind === "pan") {
      zoomAccumulator.flush();
      panGesture.mark();
      panAccumulator.push({ x: intent.deltaX, y: intent.deltaY });
      return;
    }
    flushPan();
    zoomAccumulator.push({ clientX: event.clientX, clientY: event.clientY, factor: intent.factor });
  }, [flushPan, panAccumulator, panGesture, zoomAccumulator]);

  useEffect(() => () => {
    panAccumulator.dispose();
    zoomAccumulator.dispose();
    zoomGesture.dispose();
    panGesture.dispose();
  }, [panAccumulator, panGesture, zoomAccumulator, zoomGesture]);

  useEffect(() => window.canvasTTY.canvasNavigation.onOverrideState(({ wheelActive, navigationActive }) => {
    wheelOverrideActiveRef.current = wheelActive;
    canvasOverrideActiveRef.current = navigationActive;
    viewport.current?.classList.toggle("workspace--canvas-override", navigationActive);
    setWheelOverrideActive(wheelActive);
    setCanvasOverrideActive(navigationActive);
  }), [viewport]);

  useEffect(() => bindHudInputWindows((target) => {
    const pressedButtons = new Set<CanvasNavigationMouseButton>();
    const reservedButtons = new Set<CanvasNavigationMouseButton>();
    const releaseButtons = (): void => {
      for (const button of pressedButtons) {
        window.canvasTTY.canvasNavigation.setPointerBindingState({
          button,
          pressed: false,
          altKey: false,
          ctrlKey: false,
          metaKey: false,
          shiftKey: false
        });
      }
      pressedButtons.clear();
      reservedButtons.clear();
    };
    const handlePointerDown = (event: PointerEvent): void => {
      const button = canvasNavigationMouseButtonFromDomButton(event.button);
      if (button === null) return;
      const pointerState = {
        altKey: event.altKey,
        ctrlKey: event.ctrlKey,
        metaKey: event.metaKey,
        shiftKey: event.shiftKey,
        pressedMouseButtons: new Set([button])
      };
      const reserved = (
        settingsRef.current.canvasWheelCaptureMode === "key"
        && isCanvasNavigationBindingActive(pointerState, settingsRef.current.canvasWheelOverride)
      ) || isCanvasNavigationBindingActive(pointerState, settingsRef.current.canvasNavigationOverride);
      if (reserved) {
        reservedButtons.add(button);
        event.preventDefault();
      }
      pressedButtons.add(button);
      window.canvasTTY.canvasNavigation.setPointerBindingState({
        button,
        pressed: true,
        altKey: event.altKey,
        ctrlKey: event.ctrlKey,
        metaKey: event.metaKey,
        shiftKey: event.shiftKey
      });
    };
    const handlePointerUp = (event: PointerEvent): void => {
      const button = canvasNavigationMouseButtonFromDomButton(event.button);
      if (button === null) return;
      if (reservedButtons.delete(button)) event.preventDefault();
      if (!pressedButtons.delete(button)) return;
      window.canvasTTY.canvasNavigation.setPointerBindingState({
        button,
        pressed: false,
        altKey: event.altKey,
        ctrlKey: event.ctrlKey,
        metaKey: event.metaKey,
        shiftKey: event.shiftKey
      });
    };
    target.addEventListener("pointerdown", handlePointerDown, true);
    target.addEventListener("pointerup", handlePointerUp, true);
    target.addEventListener("pointercancel", releaseButtons, true);
    target.addEventListener("blur", releaseButtons);
    return () => {
      if (!target.closed) {
        target.removeEventListener("pointerdown", handlePointerDown, true);
        target.removeEventListener("pointerup", handlePointerUp, true);
        target.removeEventListener("pointercancel", releaseButtons, true);
        target.removeEventListener("blur", releaseButtons);
      }
      releaseButtons();
    };
  }), []);

  useEffect(() => {
    const element = viewport.current;
    if (!element) return;
    const handleWheel = (event: WheelEvent): void => {
      routeCanvasWheelEvent(event, {
        focusedWidgetId: widgetFocusRef.current.id,
        captureMode: settingsRef.current.canvasWheelCaptureMode,
        wheelOverrideActive: wheelOverrideActiveRef.current,
        navigationOverrideActive: canvasOverrideActiveRef.current,
        getBounds: () => element.getBoundingClientRect(),
        applyCanvasWheel
      });
    };
    element.addEventListener("wheel", handleWheel, { capture: true, passive: false });
    return () => element.removeEventListener("wheel", handleWheel, true);
  }, [applyCanvasWheel, viewport, widgetFocusRef]);

  useEffect(() => window.canvasTTY.browser.onCanvasWheel(applyCanvasWheel), [applyCanvasWheel]);

  const zoomBy = useCallback((factor: number): void => {
    zoomAccumulator.flush();
    const nextZoom = clamp(cameraRef.current.zoom * factor, 0.2, 1.35);
    if (nextZoom === cameraRef.current.zoom) return;
    const bounds = viewport.current?.getBoundingClientRect();
    if (!bounds) return;
    zoomAt(
      bounds.left + bounds.width / 2,
      bounds.top + bounds.height / 2,
      nextZoom
    );
  }, [cameraRef, viewport, zoomAccumulator, zoomAt]);

  return {
    canvasOverrideActive,
    canvasOverrideActiveRef,
    routeWidgetWheelToCanvas: shouldCanvasOwnWheel({
      overFocusedWidget: true,
      captureMode: settings.canvasWheelCaptureMode,
      wheelOverrideActive,
      navigationOverrideActive: canvasOverrideActive
    }),
    zooming,
    wheelPanning,
    applyCanvasWheel,
    zoomBy
  };
}

function clamp(value: number, min: number, max: number): number {
  return Math.min(max, Math.max(min, value));
}

function cameraZoomedAt(camera: CameraState, localX: number, localY: number, zoom: number): CameraState {
  return {
    zoom,
    x: localX - (localX - camera.x) / camera.zoom * zoom,
    y: localY - (localY - camera.y) / camera.zoom * zoom
  };
}
