import { useLayoutEffect, type RefObject } from "react";

const FOCUSABLE = "button, [href], input, select, textarea, summary, [tabindex], [contenteditable='true']";

export function focusableControls(dialog: HTMLElement): HTMLElement[] {
  return Array.from(dialog.querySelectorAll<HTMLElement>(FOCUSABLE)).filter((element) =>
    element.tabIndex >= 0 && !element.matches(":disabled")
    && !element.closest("[hidden], [inert]") && element.getClientRects().length > 0
    && element.ownerDocument.defaultView?.getComputedStyle(element).visibility === "visible");
}

function focusInside(dialog: HTMLElement): void {
  if (!dialog.contains(dialog.ownerDocument.activeElement)) {
    (focusableControls(dialog)[0] ?? dialog).focus({ preventScroll: true });
  }
}

const ownScope = (dialog: HTMLElement): HTMLElement => dialog;

export function useModalFocus(
  dialogRef: RefObject<HTMLElement | null>,
  open: boolean,
  restoreFallback?: () => void,
  focusScope = ownScope
): void {
  useLayoutEffect(() => {
    const dialog = dialogRef.current;
    if (!open || !dialog) return;
    const document = dialog.ownerDocument;
    const previous = document.activeElement;
    const containFocus = (): void => focusInside(focusScope(dialog));
    const trapTab = (event: KeyboardEvent): void => {
      if (event.defaultPrevented || event.key !== "Tab" || document.activeElement?.closest('[data-shortcut-capture="true"]')) return;
      const scope = focusScope(dialog);
      const targets = focusableControls(scope);
      const current = targets.indexOf(document.activeElement as HTMLElement);
      if (current !== -1 && (event.shiftKey ? current > 0 : current < targets.length - 1)) return;
      event.preventDefault();
      (event.shiftKey ? targets.at(-1) ?? scope : targets[0] ?? scope).focus({ preventScroll: true });
    };
    document.addEventListener("keydown", trapTab, true);
    document.addEventListener("focusin", containFocus, true);
    containFocus();
    return () => {
      document.removeEventListener("keydown", trapTab, true);
      document.removeEventListener("focusin", containFocus, true);
      if (!dialog.contains(document.activeElement) && document.activeElement !== document.body) return;
      if (previous instanceof HTMLElement && previous.isConnected) {
        previous.focus({ preventScroll: true });
      } else {
        restoreFallback?.();
      }
    };
  }, [dialogRef, open, restoreFallback, focusScope]);

  useLayoutEffect(() => {
    if (open && dialogRef.current) focusInside(focusScope(dialogRef.current));
  });
}
