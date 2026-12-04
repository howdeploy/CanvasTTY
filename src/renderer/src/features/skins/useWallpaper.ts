import { useMemo, useSyncExternalStore } from "react";
import type { WallpaperId, WallpaperSummary } from "../../../../shared/contracts";
import { SKIN_MEDIA_MIME } from "../../../../shared/skinMedia";
import { duoWorkspace } from "../duo/duoWorkspaceRuntime";

export interface WallpaperAsset { summary: WallpaperSummary; src: string }
interface Entry {
  asset: WallpaperAsset | null;
  listeners: Set<() => void>;
  stop?: () => void;
  retryTimer?: ReturnType<typeof setTimeout>;
  retryAttempt: number;
  revision: number;
}
const cache = new Map<string, Entry>();
const RETRY_DELAYS_MS = [900, 2200, 4500] as const;

function wallpaperSource(): string {
  const state = duoWorkspace.get().reply?.state;
  return state?.role === "guest" && state.documentSync ? state.workspaceId ?? "guest" : "local";
}

/** One IPC read and object URL shared by all consumers of the selected asset.
 * The last subscriber releases the URL; late async reads cannot leak new URLs. */
export function useWallpaper(id: WallpaperId | null | undefined): WallpaperAsset | null {
  const source = useSyncExternalStore(duoWorkspace.subscribe, wallpaperSource);
  const cacheKey = id ? `${source}/${id}` : null;
  const store = useMemo(() => ({
    subscribe(listener: () => void): () => void {
      if (!id || !cacheKey || !window.canvasTTY.wallpapers) return () => {};
      let entry = cache.get(cacheKey);
      if (!entry) {
        entry = { asset: null, listeners: new Set(), retryAttempt: 0, revision: 0 };
        cache.set(cacheKey, entry);
      }
      const current = entry;
      current.listeners.add(listener);
      if (!current.stop) {
        const scheduleRetry = (): void => {
          if (current.asset || current.retryAttempt >= RETRY_DELAYS_MS.length) return;
          if (current.retryTimer) clearTimeout(current.retryTimer);
          const delay = RETRY_DELAYS_MS[current.retryAttempt++];
          current.retryTimer = setTimeout(() => {
            current.retryTimer = undefined;
            if (cache.get(cacheKey) === current && current.listeners.size > 0 && !current.asset) {
              void refresh(true);
            }
          }, delay);
        };
        const refresh = async (fromRetry = false): Promise<void> => {
          if (!fromRetry) {
            current.retryAttempt = 0;
            if (current.retryTimer) {
              clearTimeout(current.retryTimer);
              current.retryTimer = undefined;
            }
          }
          const revision = ++current.revision;
          try {
            const result = await window.canvasTTY.wallpapers.read(id);
            if (cache.get(cacheKey) !== current || revision !== current.revision) return;
            const previous = current.asset;
            current.asset = result ? { summary: result.summary, src: URL.createObjectURL(new Blob([new Uint8Array(result.bytes)], { type: SKIN_MEDIA_MIME[result.summary.media.format] })) } : null;
            if (current.asset) {
              current.retryAttempt = 0;
              if (current.retryTimer) {
                clearTimeout(current.retryTimer);
                current.retryTimer = undefined;
              }
            } else if (source !== "local") {
              scheduleRetry();
            }
            for (const notify of current.listeners) notify();
            if (previous) URL.revokeObjectURL(previous.src);
          } catch {
            if (cache.get(cacheKey) === current && revision === current.revision && !current.asset) {
              scheduleRetry();
            }
          }
        };
        current.stop = window.canvasTTY.wallpapers.onChanged(() => void refresh(false));
        void refresh(false);
      }
      return () => {
        current.listeners.delete(listener);
        if (current.listeners.size === 0) {
          if (current.retryTimer) clearTimeout(current.retryTimer);
          current.stop?.();
          if (current.asset) URL.revokeObjectURL(current.asset.src);
          cache.delete(cacheKey);
        }
      };
    },
    snapshot: (): WallpaperAsset | null => cacheKey ? cache.get(cacheKey)?.asset ?? null : null
  }), [cacheKey, id, source]);
  return useSyncExternalStore(store.subscribe, store.snapshot);
}
