import type { WindowState } from "../shared/contracts";

export interface WindowStateSource {
  webContents?: { isOffscreen?(): boolean };
  isMaximized(): boolean;
  isFullScreen(): boolean;
  isVisible?(): boolean;
  isMinimized?(): boolean;
}

export type WindowStateEvent = "maximize" | "unmaximize" | "enter-full-screen" | "leave-full-screen" | "show" | "hide" | "minimize" | "restore";

export interface WindowStateObservable extends WindowStateSource {
  on(event: WindowStateEvent, listener: () => void): void;
  off(event: WindowStateEvent, listener: () => void): void;
}

const openAniSessions = new WeakMap<WindowStateSource, { disconnect(): void; streaming: boolean }>();

export function setOpenAniSession(window: WindowStateSource, session?: { disconnect(): void; streaming: boolean }): void {
  if (session) openAniSessions.set(window, session);
  else openAniSessions.delete(window);
}

export function disconnectOpenAni(window: WindowStateSource | null): void {
  if (window) openAniSessions.get(window)?.disconnect();
}

export function readWindowState(
  window: WindowStateSource | null,
  platform: NodeJS.Platform = process.platform
): WindowState {
  if (window?.webContents?.isOffscreen?.()) {
    return { embedded: true, isMacOS: platform === "darwin", visible: true, maximized: true, fullscreen: false };
  }
  const session = window && openAniSessions.get(window);
  return {
    ...(session && { openAniConnected: true }),
    isMacOS: platform === "darwin",
    maximized: window?.isMaximized() ?? false,
    fullscreen: window?.isFullScreen() ?? false,
    ...(window?.isVisible ? { visible: !!session?.streaming || (window.isVisible() && !window.isMinimized?.()) } : {})
  };
}

export function observeWindowState(
  window: WindowStateObservable,
  publish: (state: WindowState) => void,
  platform: NodeJS.Platform = process.platform
): () => void {
  const notify = (): void => publish(readWindowState(window, platform));
  const events: WindowStateEvent[] = ["maximize", "unmaximize", "enter-full-screen", "leave-full-screen", "show", "hide", "minimize", "restore"];
  for (const event of events) window.on(event, notify);
  return () => {
    for (const event of events) window.off(event, notify);
  };
}

export function createWindowStateObserver<TWindow extends WindowStateObservable>(
  publish: (window: TWindow, state: WindowState) => void,
  platform: NodeJS.Platform = process.platform
): (window: TWindow | null) => void {
  let observedWindow: TWindow | null = null;
  let stopObserving: (() => void) | null = null;

  return (window) => {
    if (observedWindow === window) return;
    stopObserving?.();
    stopObserving = null;
    observedWindow = window;
    if (window) stopObserving = observeWindowState(window, (state) => publish(window, state), platform);
  };
}
