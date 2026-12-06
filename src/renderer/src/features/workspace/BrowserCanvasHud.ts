import { useLayoutEffect, useRef } from "react";
import { isLocalBrowserCanvasHudPanel, type BrowserCanvasHudPanelId } from "../../../../shared/browserCanvasHud";
import { normalizeCanvasWheelDeltas } from "../../../../shared/canvasNavigation";
import type { BrowserCanvasHudPanelBounds, BrowserViewportClipBounds } from "../../../../shared/contracts";
import { hudContentForSlot } from "./CanvasHudPanel";
import { applyHudAppearance, closeHudDocument, openHudDocument } from "./browserHudDocument";
import { restoreHudControlFocus } from "./browserHudInputWindows";
import { bindHudFocus } from "./bindBrowserHudFocus";
import type { CanvasWheelInput } from "./useCanvasWheelNavigation";

interface MountedPanel {
  id: BrowserCanvasHudPanelId;
  slot: HTMLElement;
  host: HTMLDivElement;
}

const NO_RECTS: readonly BrowserViewportClipBounds[] = [];

export interface WorkspaceBrowserHud {
  root: HTMLElement;
  enabled: boolean;
  remarkPopover: HTMLElement | null;
  reservedWheel: boolean;
  applyCanvasWheel(input: CanvasWheelInput): void;
}

export interface BrowserHudCoverage {
  root: HTMLElement;
  enabled: boolean;
  rects: readonly BrowserViewportClipBounds[];
}

interface BrowserCanvasHudProps {
  root: HTMLElement | null;
  workspace: WorkspaceBrowserHud | null;
  topLayerDialogOpen: boolean;
  onCoverageChange(coverage: BrowserHudCoverage): void;
}

export default function BrowserCanvasHud({
  root, workspace, topLayerDialogOpen, onCoverageChange
}: BrowserCanvasHudProps): null {
  const workspaceRef = useRef(workspace);
  workspaceRef.current = workspace;
  const modal = useRef(topLayerDialogOpen);
  modal.current = topLayerDialogOpen;
  const syncNow = useRef<(() => void) | null>(null);

  useLayoutEffect(() => {
    const area = root;
    if (!area) return;
    const api = window.canvasTTY.browser;
    const guests = new Map<BrowserCanvasHudPanelId, Window>();
    const opening = new Map<BrowserCanvasHudPanelId, AbortController>();
    const retries = new Map<BrowserCanvasHudPanelId, number>();
    const bindings = new Map<HTMLElement, () => void>();
    const lastFocus = new Map<BrowserCanvasHudPanelId, HTMLElement>();
    const styled = new WeakSet<Document>();
    const focus = bindHudFocus(area);
    let disposed = false;
    let appearanceChanged = true;
    let previousLayout = "";
    let previousCoverage: { root: HTMLElement; enabled: boolean; key: string } | null = null;
    let frame = 0;

    function schedule(): void {
      if (!disposed && !frame) frame = requestAnimationFrame(sync);
    }
    function restyle(): void {
      appearanceChanged = true;
      schedule();
    }
    function ensureGuest(id: BrowserCanvasHudPanelId): void {
      if (opening.has(id) || retries.has(id)) return;
      const request = new AbortController();
      opening.set(id, request);
      void openHudDocument(id, request.signal).catch(() => null).then((panel) => {
        opening.delete(id);
        if (disposed) {
          closeHudDocument(panel);
          return;
        }
        if (panel && !panel.closed) {
          guests.set(id, panel);
        } else {
          // Retry a failed guest while the panel is still needed.
          retries.set(id, window.setTimeout(() => { retries.delete(id); schedule(); }, 1000));
        }
        schedule();
      });
    }

    const bind = (panel: MountedPanel): void => {
      const { id, slot, host } = panel;
      const wheel = (event: WheelEvent): void => {
        const canvas = workspaceRef.current;
        if (!canvas || isLocalBrowserCanvasHudPanel(id) || host.ownerDocument === document) return;
        const local = host.querySelector('[data-canvas-wheel-priority="local"]');
        if (local && !canvas.reservedWheel && !event.ctrlKey && !event.metaKey) return;
        const bounds = slot.getBoundingClientRect();
        event.preventDefault();
        event.stopPropagation();
        canvas.applyCanvasWheel({
          ...normalizeCanvasWheelDeltas(event.deltaX, event.deltaY, event.deltaMode, canvas.root.getBoundingClientRect()),
          clientX: bounds.left + event.clientX, clientY: bounds.top + event.clientY,
          ctrlKey: event.ctrlKey, metaKey: event.metaKey
        });
      };
      const key = (event: KeyboardEvent): void => {
        focus.exit(slot, host, event);
      };
      const changed = new MutationObserver(schedule);
      changed.observe(slot, { attributes: true, attributeFilter: ["style", "class", "hidden", "data-hud-tab-stop"] });
      const rememberFocus = (): void => {
        // Chromium restores the owner's active element when native focus returns.
        // Leaving a proxy focused would immediately send Tab or a canvas click back to the HUD.
        const proxy = document.activeElement;
        if (host.ownerDocument !== document && proxy instanceof HTMLElement && proxy.hasAttribute("data-browser-hud-slot")) {
          proxy.blur();
        }
        const active = host.ownerDocument.activeElement;
        if (active && host.contains(active)) lastFocus.set(id, active as HTMLElement);
      };
      host.addEventListener("focusin", rememberFocus);
      sizes.observe(host);
      sizes.observe(slot);
      host.addEventListener("wheel", wheel, { capture: true, passive: false });
      host.addEventListener("keydown", key);
      bindings.set(slot, () => {
        changed.disconnect();
        host.removeEventListener("focusin", rememberFocus);
        sizes.unobserve(host);
        sizes.unobserve(slot);
        host.removeEventListener("wheel", wheel, true);
        host.removeEventListener("keydown", key);
      });
    };

    const sync = (): void => {
      if (disposed) return;
      cancelAnimationFrame(frame);
      frame = 0;
      const canvas = workspaceRef.current;
      observeWorkspace(canvas?.root ?? null);
      const panels: MountedPanel[] = [];
      const slots = Array.from(canvas?.root.querySelectorAll<HTMLElement>("[data-browser-hud-slot]") ?? []);
      slots.push(...area.querySelectorAll<HTMLElement>(":scope > [data-browser-hud-slot]"));
      for (const slot of slots) {
        const content = hudContentForSlot.get(slot);
        if (content) panels.push({ slot, ...content });
      }
      const mounted = new Set(panels.map(({ slot }) => slot));
      const activeHosts = new Set(panels.map(({ host }) => host));
      for (const [slot, unbind] of bindings) {
        if (mounted.has(slot)) continue;
        unbind();
        bindings.delete(slot);
        const content = hudContentForSlot.get(slot);
        if (content && !activeHosts.has(content.host)) {
          content.host.remove();
          lastFocus.delete(content.id);
        }
      }

      let restore: { target: HTMLElement; nativeId: BrowserCanvasHudPanelId | null } | undefined;
      const popover = canvas?.remarkPopover;
      const remark = popover?.isConnected && getComputedStyle(popover).visibility === "visible"
        ? popover.getBoundingClientRect() : null;
      const themes = new Map<HTMLElement, CSSStyleDeclaration>();
      for (const panel of panels) {
        const { id, slot, host } = panel;
        if (!bindings.has(slot)) bind(panel);
        const guest = guests.get(id);
        const windowPanel = isLocalBrowserCanvasHudPanel(id);
        const privatePanel = windowPanel && id !== "titlebar";
        // A remark and the canvas panels beneath it need the same DOM stacking context.
        const beneathRemark = !windowPanel && remark && overlapsRemark(slot.getBoundingClientRect(), remark);
        const enabled = !modal.current && !beneathRemark && (windowPanel || canvas?.enabled);
        const doc = enabled && guest && !guest.closed ? guest.document : null;
        if (enabled && !doc && !slot.hidden && slot.style.display !== "none") ensureGuest(id);
        if (doc && (appearanceChanged || !styled.has(doc))) {
          const source = windowPanel ? area : canvas?.root ?? area;
          const theme = themes.get(source) ?? getComputedStyle(source);
          themes.set(source, theme);
          applyHudAppearance(doc, source, theme);
          styled.add(doc);
        }
        const target = doc?.body ?? (privatePanel ? null : slot);
        if (host.parentElement !== target) {
          const active = host.ownerDocument.activeElement;
          if (active && host.contains(active) && host.ownerDocument.hasFocus()) {
            restore = { target: active as HTMLElement, nativeId: doc ? id : null };
          } else if (doc && document.activeElement === slot) {
            const previous = lastFocus.get(id);
            if (previous?.isConnected) restore = { target: previous, nativeId: id };
          }
          if (target) target.append(host);
          else host.remove();
        }
        if (doc && id !== "titlebar") {
          const bounds = host.getBoundingClientRect();
          const width = id === "duo-footer" ? "" : `${bounds.width}px`;
          const height = `${bounds.height}px`;
          if (slot.style.width !== width) slot.style.width = width;
          if (slot.style.height !== height) slot.style.height = height;
        } else {
          slot.style.removeProperty("width");
          slot.style.removeProperty("height");
        }
        slot.tabIndex = doc && slot.dataset.hudTabStop !== "false" ? 0 : -1;
      }
      appearanceChanged = false;

      const layout: BrowserCanvasHudPanelBounds[] = [];
      const waiting: BrowserViewportClipBounds[] = [];
      // A resized editor can extend past the estimated placement rectangle.
      if (remark) {
        const { x, y, width, height } = remark;
        waiting.push({ x, y, width, height });
      }
      for (const { slot, id, host } of panels) {
        const { x, y, width, height } = slot.getBoundingClientRect();
        if (width <= 0 || height <= 0 || getComputedStyle(slot).visibility !== "visible") continue;
        if (host.isConnected && host.ownerDocument !== document) layout.push({ id, x, y, width, height });
        else if (canvas?.enabled && host.isConnected && id !== "titlebar") waiting.push({ x, y, width, height });
      }
      const key = JSON.stringify([layout, window.devicePixelRatio]);
      if (key !== previousLayout) {
        previousLayout = key;
        api.setHudLayout(layout);
        window.dispatchEvent(new Event("canvastty:hud-layout"));
      }
      if (restore) {
        const { nativeId, target } = restore;
        const ownerTarget = document.activeElement;
        if (nativeId !== null || !ownerTarget || ownerTarget === document.body || ownerTarget.hasAttribute("data-browser-hud-slot")) {
          void restoreHudControlFocus(target, api.focusHudPanel(nativeId));
        }
      }
      if (canvas) {
        const key = JSON.stringify(waiting);
        if (previousCoverage?.root !== canvas.root || previousCoverage.enabled !== canvas.enabled || previousCoverage.key !== key) {
          previousCoverage = { root: canvas.root, enabled: canvas.enabled, key };
          onCoverageChange({ root: canvas.root, enabled: canvas.enabled, rects: waiting.length ? waiting : NO_RECTS });
        }
      }
    };
    // Watch slots, not the minimap's drawing subtree, which changes on every pan frame.
    const sizes = new ResizeObserver(schedule);
    sizes.observe(area);
    const mutations = new MutationObserver(schedule);
    mutations.observe(area, { childList: true });
    const canvasMutations = new MutationObserver(schedule);
    let observedRoot: HTMLElement | null = null;
    function observeWorkspace(next: HTMLElement | null): void {
      if (next === observedRoot) return;
      if (observedRoot) sizes.unobserve(observedRoot);
      canvasMutations.disconnect();
      observedRoot = next;
      appearanceChanged = true;
      if (!next) return;
      sizes.observe(next);
      canvasMutations.observe(next, { childList: true });
      for (const corner of next.querySelectorAll("[data-hud-placement]")) canvasMutations.observe(corner, { childList: true });
    }
    const appearance = new MutationObserver(restyle);
    const app = area.closest(".app");
    if (app) appearance.observe(app, { attributes: true });
    appearance.observe(document.documentElement, { attributes: true });
    const closed = api.onHudPanelClosed((id) => {
      opening.get(id)?.abort();
      closeHudDocument(guests.get(id));
      guests.delete(id);
      previousLayout = "";
      sync();
    });
    window.addEventListener("resize", restyle);
    syncNow.current = sync;
    sync();
    return () => {
      disposed = true;
      syncNow.current = null;
      closed();
      sizes.disconnect();
      mutations.disconnect();
      canvasMutations.disconnect();
      appearance.disconnect();
      focus.dispose();
      window.removeEventListener("resize", restyle);
      cancelAnimationFrame(frame);
      for (const timer of retries.values()) clearTimeout(timer);
      for (const unbind of bindings.values()) unbind();
      api.setHudLayout([]);
      for (const request of opening.values()) request.abort();
      for (const guest of guests.values()) closeHudDocument(guest);
    };
  }, [root, onCoverageChange]);
  const popover = workspace?.remarkPopover;
  useLayoutEffect(() => {
    const sync = (): void => syncNow.current?.();
    sync();
    if (!popover) return;
    // Panning changes position, picking a reference changes visibility, and the textarea can resize.
    const changes = new MutationObserver(sync);
    changes.observe(popover, { attributes: true, attributeFilter: ["style", "class"] });
    const size = new ResizeObserver(sync);
    size.observe(popover);
    return () => {
      changes.disconnect();
      size.disconnect();
    };
  }, [popover]);
  useLayoutEffect(() => { syncNow.current?.(); }, [workspace?.root, workspace?.enabled, topLayerDialogOpen]);
  return null;
}

function overlapsRemark(panel: DOMRect, remark: DOMRect): boolean {
  return panel.left < remark.right && remark.left < panel.right
    && panel.top < remark.bottom && remark.top < panel.bottom;
}
