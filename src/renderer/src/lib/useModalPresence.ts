import { useLayoutEffect, useRef } from "react";

type AnimatedSurface = Pick<Element, "getAnimations"> | null;

export function afterModalExit(surfaces: readonly AnimatedSurface[], onFinished: () => void): () => void {
  let watching = true;
  const check = (): void => {
    if (!watching) return;
    const running = surfaces.flatMap((surface) => surface?.getAnimations() ?? []).filter((animation) =>
      (animation.pending || animation.playState === "running")
      && Number.isFinite(animation.effect?.getComputedTiming().endTime));
    if (running.length) void Promise.allSettled(running.map((animation) => animation.finished)).then(check);
    else onFinished();
  };
  check();
  return () => { watching = false; };
}

/** Report the visual lifetime of an overlay that remains mounted while it closes. */
export function useModalPresence(
  open: boolean,
  getSurfaces: () => readonly AnimatedSurface[],
  onPresenceChange?: (present: boolean) => void
): void {
  const callbacks = useRef({ getSurfaces, onPresenceChange });
  callbacks.current = { getSurfaces, onPresenceChange };
  const present = useRef(false);

  useLayoutEffect(() => {
    if (open) {
      if (!present.current) {
        present.current = true;
        callbacks.current.onPresenceChange?.(true);
      }
    } else if (present.current) {
      return afterModalExit(callbacks.current.getSurfaces(), () => {
        present.current = false;
        callbacks.current.onPresenceChange?.(false);
      });
    }
  }, [open]);

  useLayoutEffect(() => () => {
    if (!present.current) return;
    present.current = false;
    callbacks.current.onPresenceChange?.(false);
  }, []);
}
