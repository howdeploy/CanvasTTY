import { app, type BrowserWindow } from "electron";
import { createRequire } from "node:module";
import { join } from "node:path";
import type { NativeScrollPhase } from "./BrowserHistoryGesture.ts";

export interface NativeWheelEvent extends NativeScrollPhase {
  deltaX: number;
  deltaY: number;
  ctrlKey: boolean;
  metaKey: boolean;
  magnify: boolean;
}

interface GestureMonitor {
  wheelRelayVersion?: number;
  start(handle: Buffer, callback: (event: NativeWheelEvent) => boolean): () => void;
}

export function observeBrowserHistoryGestures(owner: BrowserWindow, listener: (event: NativeWheelEvent) => boolean): { stop(): void; canRelay: boolean } | null {
  if (process.platform !== "darwin" || typeof owner.getNativeWindowHandle !== "function") return null;
  const require = createRequire(join(app.getAppPath(), "package.json"));
  const path = app.isPackaged
    ? join(process.resourcesPath, "browser-gestures/browser-gestures.node")
    : join(app.getAppPath(), "build/browser-gestures", `darwin-${process.arch}`, "browser-gestures.node");
  const monitor: GestureMonitor = require(path);
  return { stop: monitor.start(owner.getNativeWindowHandle(), listener), canRelay: monitor.wheelRelayVersion === 1 };
}
