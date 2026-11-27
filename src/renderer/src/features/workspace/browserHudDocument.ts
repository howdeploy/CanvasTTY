import type { BrowserCanvasHudPanelId } from "../../../../shared/browserCanvasHud";

interface HudWindowBinding {
  attach(target: Window): void;
  detach(target: Window): void;
}

const guestWindows = new Map<Window, () => void>();
const inputBindings = new Set<HudWindowBinding>();

/** Install one input policy on the owner and each present or future trusted HUD document. */
export function bindHudInputWindows(bind: (target: Window) => () => void): () => void {
  const cleanup = new Map<Window, () => void>();
  const binding: HudWindowBinding = {
    attach(target) {
      if (!cleanup.has(target)) cleanup.set(target, bind(target));
    },
    detach(target) {
      const unbind = cleanup.get(target);
      cleanup.delete(target);
      unbind?.();
    }
  };
  inputBindings.add(binding);
  binding.attach(window);
  for (const target of guestWindows.keys()) binding.attach(target);
  return () => {
    inputBindings.delete(binding);
    for (const target of cleanup.keys()) binding.detach(target);
  };
}

function registerHudWindow(panel: Window): void {
  const onPageHide = (): void => unregisterHudWindow(panel);
  guestWindows.set(panel, onPageHide);
  panel.addEventListener("pagehide", onPageHide, { once: true });
  for (const binding of inputBindings) binding.attach(panel);
}

function unregisterHudWindow(panel: Window): void {
  const onPageHide = guestWindows.get(panel);
  if (!onPageHide) return;
  guestWindows.delete(panel);
  if (!panel.closed) panel.removeEventListener("pagehide", onPageHide);
  for (const binding of inputBindings) binding.detach(panel);
}

export function closeHudDocument(panel: Window | null | undefined): void {
  if (!panel) return;
  unregisterHudWindow(panel);
  if (!panel.closed) panel.close();
}

export async function openHudDocument(id: BrowserCanvasHudPanelId, signal?: AbortSignal): Promise<Window | null> {
  if (signal?.aborted) return null;
  const name = await window.canvasTTY.browser.requestHudWindow(id);
  if (!name || signal?.aborted) return null;
  const panel = window.open("about:blank", name);
  if (!panel) return null;
  if (signal?.aborted) {
    closeHudDocument(panel);
    return null;
  }
  const pending = new AbortController();
  const cancel = (): void => pending.abort();
  signal?.addEventListener("abort", cancel, { once: true });
  try {
    const doc = panel.document;
    doc.documentElement.dataset.browserHudPanel = id;
    doc.title = `Canvas HUD · ${id}`;
    const base = doc.createElement("base");
    base.href = document.baseURI;
    doc.head.append(base);
    panel.addEventListener("pagehide", cancel, { signal: pending.signal });
    const closed = new Promise<never>((_, reject) => {
      pending.signal.addEventListener("abort", () => reject(new Error("HUD document closed while opening.")), { once: true });
    });
    const styles = Promise.all(Array.from(document.querySelectorAll("head style, head link[rel=stylesheet]"), (source) => {
      const copy = doc.importNode(source, true);
      if (source instanceof HTMLLinkElement) {
        return new Promise<void>((resolve, reject) => {
          copy.addEventListener("load", () => resolve(), { once: true, signal: pending.signal });
          copy.addEventListener("error", reject, { once: true, signal: pending.signal });
          doc.head.append(copy);
        });
      }
      doc.head.append(copy);
    }));
    await Promise.race([styles, closed]);
    if (panel.closed || pending.signal.aborted) {
      closeHudDocument(panel);
      return null;
    }
    registerHudWindow(panel);
    return panel;
  } catch {
    closeHudDocument(panel);
    return null;
  } finally {
    signal?.removeEventListener("abort", cancel);
    pending.abort();
  }
}

/** Guest viewport units refer to the panel. Keep responsive sizes, theme and typography tied to the owner. */
export function applyHudAppearance(doc: Document, source: HTMLElement, computed: CSSStyleDeclaration): void {
  const app = source.closest<HTMLElement>(".app");
  doc.documentElement.lang = document.documentElement.lang;
  doc.documentElement.dir = document.documentElement.dir;
  doc.body.className = app?.className ?? "";
  for (const name of ["data-app-skin", "data-appearance-font"]) {
    const value = app?.getAttribute(name);
    if (value) doc.body.setAttribute(name, value);
    else doc.body.removeAttribute(name);
  }
  doc.body.style.font = computed.font;
  doc.body.style.color = computed.color;
  for (const name of Array.from(doc.body.style)) {
    if (name.startsWith("--")) doc.body.style.removeProperty(name);
  }
  for (const name of computed) {
    if (name.startsWith("--")) doc.body.style.setProperty(name, computed.getPropertyValue(name));
  }
  doc.body.style.setProperty("--hud-window-width", `${window.innerWidth}px`);
  doc.body.style.setProperty("--hud-window-height", `${window.innerHeight}px`);
}
