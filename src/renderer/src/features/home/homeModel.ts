import type {
  AgentAccountProfile,
  LimitUnavailableReason,
  LimitProviderId,
  LimitWindow,
  LimitsSnapshot,
  LocaleId,
  SessionSnapshot
} from "../../../../shared/contracts";
import { LIMIT_PROVIDERS } from "../../../../shared/contracts.ts";

const DEFAULT_LIMIT_PROVIDERS = LIMIT_PROVIDERS;

export type LimitsLoadState = "loading" | "ready" | "error";
export type HomeLimitReason = LimitUnavailableReason | "percentage-unavailable" | "reset-unavailable" | "refresh-error";

export interface HomeLimitBucketWindow {
  id: string;
  windowMinutes: number | null;
  usedPercent: number;
  resetsAt: number | null;
}

export interface HomeLimitBucket {
  id: string;
  label: string;
  window: HomeLimitBucketWindow;
}

export interface HomeLimitRow {
  accountProfileId?: string;
  accountProfileName?: string;
  provider: LimitProviderId;
  state: "loading" | "available" | "stale" | "unavailable" | "error";
  window: HomeLimitWindow | null;
  buckets?: HomeLimitBucket[];
  reason: HomeLimitReason | null;
}

export interface HomeLimitWindow {
  id: string;
  windowMinutes: number;
  usedPercent: number;
  resetsAt: number;
}

export interface HomeModel {
  limitRows: HomeLimitRow[];
  sessionRows: SessionSnapshot[];
}

export function selectHomeModel(
  sessions: readonly SessionSnapshot[],
  limits: LimitsSnapshot | null,
  limitsLoadState: LimitsLoadState,
  currentTime = Date.now(),
  limitProviders: readonly LimitProviderId[] = DEFAULT_LIMIT_PROVIDERS,
  accountProfiles: readonly Pick<AgentAccountProfile, "id" | "provider" | "name" | "limitsEnabled" | "executableOnly">[] = []
): HomeModel {
  const newestFirst = [...sessions].sort((left, right) => right.startedAt - left.startedAt);
  const selectedLimitProviders = new Set(limitProviders);

  return {
    limitRows: DEFAULT_LIMIT_PROVIDERS
      .filter((provider) => selectedLimitProviders.has(provider))
      .flatMap((provider) => {
        const profiles = accountProfiles.filter((p) => p.provider === provider && !p.executableOnly);
        if (profiles.length > 0) return profiles.filter((p) => p.limitsEnabled).map((p) => ({
          ...selectProviderLimit(provider, limits, limitsLoadState, currentTime, p.id),
          accountProfileId: p.id, accountProfileName: p.name
        }));
        return [selectProviderLimit(provider, limits, limitsLoadState, currentTime)];
      }),
    sessionRows: newestFirst
  };
}

export function formatLimitDuration(totalMinutes: number, locale: LocaleId): string {
  const daySuffix = locale === "ru" ? "д" : "d";
  const hourSuffix = locale === "ru" ? "ч" : "h";
  const minuteSuffix = locale === "ru" ? "м" : "m";
  const days = Math.floor(totalMinutes / 1_440);
  const hours = Math.floor((totalMinutes % 1_440) / 60);
  const minutes = totalMinutes % 60;
  const parts: string[] = [];

  if (days > 0) parts.push(`${days} ${daySuffix}`);
  if (hours > 0) parts.push(`${hours} ${hourSuffix}`);
  if (minutes > 0 || parts.length === 0) parts.push(`${minutes} ${minuteSuffix}`);
  return parts.join(" ");
}

export function formatResetCountdown(resetsAt: number, currentTime: number, locale: LocaleId): string {
  const totalMinutes = Math.ceil((resetsAt - currentTime) / 60_000);
  if (totalMinutes <= 0) return locale === "ru" ? "Сброс" : "Reset";

  const totalHours = Math.floor(totalMinutes / 60);
  const minutes = totalMinutes % 60;
  if (totalMinutes < 1_440) {
    return `${String(totalHours).padStart(2, "0")}:${String(minutes).padStart(2, "0")}`;
  }

  const days = Math.floor(totalHours / 24);
  const hours = totalHours % 24;
  return locale === "ru"
    ? `${days}д ${String(hours).padStart(2, "0")}ч`
    : `${days}d ${String(hours).padStart(2, "0")}h`;
}

function selectProviderLimit(
  provider: LimitProviderId,
  snapshot: LimitsSnapshot | null,
  loadState: LimitsLoadState,
  currentTime: number,
  accountProfileId?: string
): HomeLimitRow {
  if (!snapshot) {
    return {
      provider,
      state: loadState === "loading" ? "loading" : "error",
      window: null,
      reason: loadState === "loading" ? null : "refresh-error"
    };
  }

  const providerSnapshot = snapshot.providers.find((entry) => entry.provider === provider && entry.accountProfileId === accountProfileId);
  if (!providerSnapshot) {
    return {
      provider,
      state: loadState === "loading" ? "loading" : "error",
      window: null,
      reason: loadState === "loading" ? null : "refresh-error"
    };
  }

  if (providerSnapshot.state === "unavailable") {
    return {
      provider,
      state: "unavailable",
      window: null,
      reason: providerSnapshot.reason
    };
  }

  const window = selectPreferredWindow(providerSnapshot.windows, currentTime);
  const buckets = selectProviderBuckets(providerSnapshot.windows, currentTime);
  const refreshFailed = loadState === "error";
  if (!window && buckets.length === 0) {
    const hasDefaultUsage = providerSnapshot.windows.some((candidate) => (
      candidate.isDefaultBucket
      && candidate.usedPercent !== null
      && Number.isFinite(candidate.usedPercent)
    ));
    return {
      provider,
      state: providerSnapshot.state === "stale" || refreshFailed ? "stale" : "unavailable",
      window: null,
      reason: providerSnapshot.state === "stale"
        ? providerSnapshot.reason
        : refreshFailed
          ? "refresh-error"
          : hasDefaultUsage
            ? "reset-unavailable"
            : "percentage-unavailable"
    };
  }

  return {
    provider,
    state: providerSnapshot.state === "stale" || refreshFailed ? "stale" : "available",
    window,
    ...(buckets.length > 1 ? { buckets } : {}),
    reason: providerSnapshot.state === "stale"
      ? providerSnapshot.reason
      : refreshFailed
        ? "refresh-error"
        : null
  };
}

function formatBucketLabel(raw: string): string {
  const trimmed = raw.trim();
  if (/^gemini\s+models?$/i.test(trimmed)) return "Gemini";
  if (/^claude\s+and\s+gpt\s+models?$/i.test(trimmed)) return "Claude / GPT";
  return trimmed.replace(/\s+models?$/i, "").trim() || trimmed;
}

function selectProviderBuckets(windows: readonly LimitWindow[], currentTime: number): HomeLimitBucket[] {
  const grouped = new Map<string, { label: string; windows: LimitWindow[] }>();
  for (const candidate of windows) {
    if (!candidate.bucketLabel) continue;
    let group = grouped.get(candidate.bucketId);
    if (!group) {
      group = { label: candidate.bucketLabel, windows: [] };
      grouped.set(candidate.bucketId, group);
    }
    group.windows.push(candidate);
  }
  if (grouped.size <= 1) return [];

  const result: HomeLimitBucket[] = [];
  for (const [id, group] of grouped) {
    const usable = group.windows.filter((candidate) => (
      candidate.usedPercent !== null && Number.isFinite(candidate.usedPercent)
    ));
    if (usable.length === 0) continue;
    usable.sort((left, right) => {
      const leftMinutes = left.windowMinutes ?? -1;
      const rightMinutes = right.windowMinutes ?? -1;
      if (leftMinutes !== rightMinutes) return rightMinutes - leftMinutes;
      const leftHasReset = left.resetsAt !== null && Number.isFinite(left.resetsAt) && left.resetsAt > currentTime ? 0 : 1;
      const rightHasReset = right.resetsAt !== null && Number.isFinite(right.resetsAt) && right.resetsAt > currentTime ? 0 : 1;
      if (leftHasReset !== rightHasReset) return leftHasReset - rightHasReset;
      return left.id.localeCompare(right.id);
    });
    const best = usable[0]!;
    const resetsAt = best.resetsAt !== null && Number.isFinite(best.resetsAt) && best.resetsAt > currentTime - 3_600_000
      ? best.resetsAt
      : null;
    result.push({
      id,
      label: formatBucketLabel(group.label),
      window: {
        id: best.id,
        windowMinutes: best.windowMinutes,
        usedPercent: Math.max(0, Math.min(100, best.usedPercent!)),
        resetsAt
      }
    });
  }
  return result;
}

function selectPreferredWindow(windows: readonly LimitWindow[], currentTime: number): HomeLimitWindow | null {
  const candidates = windows
    .filter((window) => (
      window.isDefaultBucket
      && window.windowMinutes !== null
      && Number.isFinite(window.windowMinutes)
      && window.windowMinutes > 0
      && window.usedPercent !== null
      && Number.isFinite(window.usedPercent)
      && window.resetsAt !== null
      && Number.isFinite(window.resetsAt)
    ));
  const future = candidates.filter((window) => window.resetsAt! > currentTime);
  const selected = (future.length > 0 ? future : candidates)
    .sort((left, right) => (
      right.windowMinutes! - left.windowMinutes!
      || left.resetsAt! - right.resetsAt!
    ))[0];
  if (!selected) return null;

  return {
    id: selected.id,
    windowMinutes: selected.windowMinutes!,
    usedPercent: clampPercent(selected.usedPercent!),
    resetsAt: selected.resetsAt!
  };
}

function clampPercent(value: number): number {
  return Math.min(100, Math.max(0, value));
}
