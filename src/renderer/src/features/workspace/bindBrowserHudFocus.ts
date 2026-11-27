import { focusableControls } from "../../lib/useModalFocus";
import { hudContentForSlot } from "./CanvasHudPanel";
import { isPreparingHudDialog, takeHudDialogOrigin } from "./browserHudFocus";

export function bindHudFocus(root: HTMLElement) {
  const api = window.canvasTTY.browser;
  let backwards = false;
  const direction = (event: KeyboardEvent): void => {
    if (event.key === "Tab") backwards = event.shiftKey;
  };
  const enter = async (slot: HTMLElement, reverse: boolean): Promise<void> => {
    const content = hudContentForSlot.get(slot);
    if (!content) return;
    const origin = takeHudDialogOrigin(slot);
    const controls = focusableControls(content.host);
    const target = origin?.isConnected && content.host.contains(origin) ? origin : reverse ? controls.at(-1) : controls[0];
    if (!target) return;
    if (content.host.ownerDocument !== document && !await api.focusHudPanel(content.id)) return;
    if (target.isConnected) target.focus({ preventScroll: true });
  };
  const ownerFocused = (event: FocusEvent): void => {
    const slot = event.target;
    if (slot instanceof HTMLElement && hudContentForSlot.has(slot) && !isPreparingHudDialog(slot)) {
      void enter(slot, backwards);
    }
  };
  const exit = (slot: HTMLElement, host: HTMLElement, event: KeyboardEvent): void => {
    if (event.key !== "Tab" || event.defaultPrevented || host.ownerDocument === document) return;
    const current = host.ownerDocument.activeElement;
    const controls = focusableControls(host);
    if (current !== (event.shiftKey ? controls[0] : controls.at(-1))) return;
    const ownerControls = focusableControls(document.body);
    const index = ownerControls.indexOf(slot);
    if (index < 0) return;
    event.preventDefault();
    backwards = event.shiftKey;
    const target = ownerControls[(index + (backwards ? -1 : 1) + ownerControls.length) % ownerControls.length];
    if (target.dataset.browserHudSlot) void enter(target, backwards);
    else void api.focusHudPanel(null).then((ok) => {
      if (ok && target.isConnected) target.focus({ preventScroll: true });
    });
  };
  document.addEventListener("keydown", direction, true);
  root.addEventListener("focusin", ownerFocused);
  return { exit, dispose() {
    document.removeEventListener("keydown", direction, true);
    root.removeEventListener("focusin", ownerFocused);
  } };
}
