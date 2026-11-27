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

export function registerHudWindow(panel: Window): void {
  const onPageHide = (): void => unregisterHudWindow(panel);
  guestWindows.set(panel, onPageHide);
  panel.addEventListener("pagehide", onPageHide, { once: true });
  for (const binding of inputBindings) binding.attach(panel);
}

export function unregisterHudWindow(panel: Window): void {
  const onPageHide = guestWindows.get(panel);
  if (!onPageHide) return;
  guestWindows.delete(panel);
  if (!panel.closed) panel.removeEventListener("pagehide", onPageHide);
  for (const binding of inputBindings) binding.detach(panel);
}
