import { useCallback, useLayoutEffect, useRef } from "react";
import { BROWSER_CANVAS_HUD_PANEL_IDS } from "../../../../shared/browserCanvasHud";
import { bindHudInputWindows } from "./browserHudInputWindows";
import { hudContentForSlot } from "./CanvasHudPanel";

const dialogOrigins = new WeakMap<HTMLElement, HTMLElement>();
let pendingDialogTransfers = 0;
const dialogReturnSlots = new WeakSet<HTMLElement>();
let pendingActionFocus: AbortController | null = null;

export function takeHudDialogOrigin(slot: HTMLElement): HTMLElement | undefined {
  const origin = dialogOrigins.get(slot);
  dialogOrigins.delete(slot);
  return origin;
}

export function isPreparingHudDialog(slot: HTMLElement): boolean {
  return pendingDialogTransfers > 0 || dialogReturnSlots.has(slot);
}

function hudPanelForElement(element: HTMLElement) {
  const panel = element.ownerDocument.documentElement.dataset.browserHudPanel;
  return BROWSER_CANVAS_HUD_PANEL_IDS.find((id) => id === panel);
}

export function ownerHudSlot(element: HTMLElement): HTMLElement | null {
  const id = hudPanelForElement(element);
  return id ? document.querySelector<HTMLElement>(`[data-browser-hud-slot="${id}"]`) : null;
}

/** Give a modal an owner-document return target even when its trigger lives in a native HUD view. */
export async function openHudDialog(trigger: HTMLElement, open: () => void): Promise<void> {
  const slot = ownerHudSlot(trigger);
  if (slot) {
    // Native focus can restore any previous owner slot before the IPC reply arrives.
    pendingDialogTransfers++;
    try {
      if (await window.canvasTTY.browser.focusHudPanel(null).catch(() => false) && slot.isConnected) {
        dialogOrigins.set(slot, trigger);
        // The owner can also receive native focus after the reply, while this slot
        // is still the return target. Allow entry again once focus moves into the dialog.
        dialogReturnSlots.add(slot);
        const release = () => dialogReturnSlots.delete(slot);
        slot.addEventListener("blur", release, { once: true });
        slot.focus({ preventScroll: true });
        if (document.activeElement !== slot) {
          slot.removeEventListener("blur", release);
          release();
        }
      }
    } finally {
      pendingDialogTransfers--;
    }
  }
  open();
}

export async function focusHudElement(element: HTMLElement | null, stillWanted = () => true): Promise<boolean> {
  if (!element?.isConnected || !stillWanted()) return false;
  const ownerDocument = element.ownerDocument;
  const panel = hudPanelForElement(element);
  if (ownerDocument !== document && panel === undefined) return false;
  if ((panel !== undefined || !ownerDocument.hasFocus())
    && !await window.canvasTTY.browser.focusHudPanel(panel ?? null).catch(() => false)) return false;
  if (!element.isConnected || element.ownerDocument !== ownerDocument || !stillWanted()) return false;
  element.focus({ preventScroll: true });
  return ownerDocument.activeElement === element;
}

function isActionFocusTarget(target: EventTarget | null, button: HTMLButtonElement | null): boolean {
  return button !== null && (target === button || (target instanceof HTMLElement
    && hudContentForSlot.get(target)?.host.contains(button) === true));
}

function hasOtherFocus(button: HTMLButtonElement): boolean {
  const active = document.activeElement;
  return document.hasFocus() && active !== null && active !== document.body && active !== document.documentElement
    && !isActionFocusTarget(active, button);
}

/** A private fullscreen button can be mounted but disconnected until its next native layout. */
function waitForActionFocus(buttonRef: { readonly current: HTMLButtonElement | null }, suspended: () => boolean) {
  pendingActionFocus?.abort();
  const request = new AbortController();
  pendingActionFocus = request;
  const cancel = (): void => request.abort();
  const { signal } = request;
  const unbind = bindHudInputWindows((view) => {
    const onFocus = (event: FocusEvent): void => {
      if (event.target !== view.document.body && event.target !== view.document.documentElement
        && !isActionFocusTarget(event.target, buttonRef.current)) cancel();
    };
    const onTab = (event: KeyboardEvent): void => {
      if (event.key === "Tab") cancel();
    };
    view.addEventListener("focusin", onFocus, true);
    view.addEventListener("pointerdown", cancel, true);
    view.addEventListener("keydown", onTab, true);
    return () => {
      view.removeEventListener("focusin", onFocus, true);
      view.removeEventListener("pointerdown", cancel, true);
      view.removeEventListener("keydown", onTab, true);
    };
  });
  const unbindPage = window.canvasTTY.browser.onCanvasPointer?.((event) => {
    if (event.type === "down") cancel();
  });
  signal.addEventListener("abort", () => {
    unbind();
    unbindPage?.();
    if (pendingActionFocus === request) pendingActionFocus = null;
  }, { once: true });

  let running = false;
  let repeat = false;
  const attempt = async (): Promise<void> => {
    if (signal.aborted || suspended()) return;
    if (running) {
      repeat = true;
      return;
    }
    const button = buttonRef.current;
    if (!button?.isConnected || button.getClientRects().length === 0
      || button.ownerDocument.defaultView?.getComputedStyle(button).visibility !== "visible") return;
    if (hasOtherFocus(button)) {
      cancel();
      return;
    }
    const slot = ownerHudSlot(button);
    if (button.ownerDocument !== document && (slot?.tabIndex !== 0 || getComputedStyle(slot).visibility !== "visible")) return;
    const stillWanted = (): boolean => !signal.aborted && !suspended() && buttonRef.current === button && !hasOtherFocus(button);
    running = true;
    const focused = await focusHudElement(button, stillWanted);
    running = false;
    if (focused) cancel();
    else if (repeat) {
      repeat = false;
      void attempt();
    }
  };
  window.addEventListener("canvastty:hud-layout", () => { void attempt(); }, { signal });
  return { attempt, cancel };
}

export function useHudActionButton(suspended: boolean) {
  const current = useRef<HTMLButtonElement | null>(null);
  const blocked = useRef(suspended);
  blocked.current = suspended;
  const pending = useRef<ReturnType<typeof waitForActionFocus> | null>(null);
  const restore = useCallback(() => {
    pending.current?.cancel();
    pending.current = waitForActionFocus(current, () => blocked.current);
    queueMicrotask(() => { void pending.current?.attempt(); });
  }, []);
  const attach = useCallback((button: HTMLButtonElement | null) => {
    const previous = current.current;
    current.current = button;
    if (button === null && previous && previous.ownerDocument.hasFocus() && previous.ownerDocument.activeElement === previous) restore();
    else if (button !== null) queueMicrotask(() => { void pending.current?.attempt(); });
  }, [restore]);
  const wasOrigin = useCallback((element: HTMLElement) => {
    const isOrigin = isActionFocusTarget(element, current.current);
    if (isOrigin) dialogOrigins.delete(element);
    return isOrigin;
  }, []);
  useLayoutEffect(() => { void pending.current?.attempt(); }, [suspended]);
  useLayoutEffect(() => () => pending.current?.cancel(), []);
  return { attach, restore, wasOrigin };
}
