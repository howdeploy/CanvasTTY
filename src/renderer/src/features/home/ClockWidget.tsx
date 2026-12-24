import { useEffect, useMemo, useRef, useState } from "react";
import type { AppSettings, LocaleId, SessionSnapshot, SystemUptimeSnapshot } from "../../../../shared/contracts";
import {
  MAX_HOME_TIMERS,
  formatHomeClock,
  formatTimer,
  formatUptimeDuration,
  normalizeHomeTime,
  timerAction,
  timerRemaining,
  type HomeTimer
} from "../../../../shared/homeTime";
import { UiIcon } from "../../components/UiIcon";
import { PROVIDERS } from "../../lib/providers";
import { ClockTile } from "./ClockTile";
import { PixelDigits } from "./PixelDigits";
import "./homeTime.css";

export default function ClockWidget({ locale, now, settings, sessions = [], onFocusSession, onChange, onConfigure }: {
  locale: LocaleId;
  now: Date;
  settings: AppSettings;
  sessions?: SessionSnapshot[];
  onFocusSession?(session: SessionSnapshot): void;
  onChange?(patch: Partial<AppSettings>): Promise<void>;
  onConfigure(): void;
}): React.JSX.Element {
  const config = useMemo(() => normalizeHomeTime(settings.homeTime), [settings.homeTime]);
  const ru = locale === "ru", formatLocale = ru ? "ru-RU" : "en-GB";
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [tick, setTick] = useState(() => now.getTime());
  const [uptime, setUptime] = useState<SystemUptimeSnapshot | null>(null);
  const bgInputRef = useRef<HTMLInputElement>(null);

  const showTimersSection = config.showTimers && (config.rightPanel === "timers" || config.rightPanel === "both");
  const hasAnyStat = config.stats.pcUptime || config.stats.canvasUptime || config.stats.longestAgentSession || config.stats.activeAgents;
  const showStatsSection = !config.centerClock && (config.rightPanel === "stats" || config.rightPanel === "both") && hasAnyStat;
  const hasWorldClocks = config.clocks.length > 1;
  const hasRightPanel = !config.centerClock && (showTimersSection || showStatsSection || hasWorldClocks);
  const centered = config.centerClock || !hasRightPanel;

  const ticking = config.showSeconds
    || showStatsSection
    || (showTimersSection && config.timers.some(timer => timer.status === "running" && timerRemaining(timer, Date.now()) > 0));

  useEffect(() => {
    if (!ticking) return;
    let handle: number;
    const update = (): void => { setTick(Date.now()); handle = window.setTimeout(update, 1000 - Date.now() % 1000); };
    const wake = (): void => { window.clearTimeout(handle); update(); };
    update();
    document.addEventListener("visibilitychange", wake);
    return () => { window.clearTimeout(handle); document.removeEventListener("visibilitychange", wake); };
  }, [ticking]);

  useEffect(() => {
    if (!showStatsSection || !window.canvasTTY?.systemUptime) return;
    let alive = true;
    const load = (): void => {
      void window.canvasTTY.systemUptime().then(snapshot => {
        if (alive) setUptime(snapshot);
      }).catch(() => undefined);
    };
    load();
    const interval = window.setInterval(load, 30_000);
    const onVisible = (): void => { if (document.visibilityState === "visible") load(); };
    document.addEventListener("visibilitychange", onVisible);
    return () => {
      alive = false;
      window.clearInterval(interval);
      document.removeEventListener("visibilitychange", onVisible);
    };
  }, [showStatsSection]);

  const currentMs = ticking ? tick : now.getTime();
  const current = new Date(currentMs);
  const first = formatHomeClock(config.clocks[0], current, formatLocale, config);
  const zoneLabel = (zone: string): string => zone === "local" ? (ru ? "Местное время" : "Local time") : zone.replaceAll("_", " ");

  const agentStats = useMemo(() => {
    const agentSessions = sessions.filter(session => session.provider !== "terminal");
    const workingCount = agentSessions.filter(session => session.status === "working" || session.status === "needs_approval").length;
    const liveCandidates = agentSessions.filter(session => session.exitCode === null && session.status !== "unavailable");
    const pool = liveCandidates.length > 0 ? liveCandidates : agentSessions;
    let longest: SessionSnapshot | null = null;
    for (const session of pool) {
      if (!Number.isFinite(session.startedAt) || session.startedAt <= 0) continue;
      if (!longest || session.startedAt < longest.startedAt) longest = session;
    }
    return { totalCount: agentSessions.length, workingCount, longest };
  }, [sessions]);

  const importBackground = async (file: File): Promise<void> => {
    if (!onChange || busy) return;
    setBusy(true);
    setError("");
    try {
      const { installClockBackground } = await import("./avatarMedia");
      const saved = await installClockBackground(file);
      try {
        await onChange({ homeClockWallpaper: saved.id });
      } catch {
        await window.canvasTTY.wallpapers.remove(saved.id).catch(() => undefined);
        setError(ru ? "Не удалось сохранить фон часов." : "Could not save the clock background.");
      }
    } catch {
      setError(ru ? "Выберите GIF, PNG или WebP до 20 МБ." : "Choose a GIF, PNG or WebP up to 20 MB.");
    } finally {
      setBusy(false);
      if (bgInputRef.current) bgInputRef.current.value = "";
    }
  };

  const clearBackground = async (): Promise<void> => {
    if (!onChange || busy || !settings.homeClockWallpaper) return;
    setBusy(true);
    setError("");
    try {
      await onChange({ homeClockWallpaper: null });
    } catch {
      setError(ru ? "Не удалось убрать фон часов." : "Could not remove the clock background.");
    } finally {
      setBusy(false);
    }
  };

  const changeTimer = async (timer: HomeTimer, action: "start" | "pause" | "reset" | "remove"): Promise<void> => {
    if (!onChange || busy) return;
    setBusy(true); setError("");
    try {
      await onChange({
        homeTime: {
          ...config,
          timers: action === "remove"
            ? config.timers.filter(t => t.id !== timer.id)
            : config.timers.map(t => t.id === timer.id ? timerAction(t, action, Date.now()) : t)
        }
      });
    } catch { setError(ru ? "Не удалось сохранить таймер." : "Could not save timer."); }
    finally { setBusy(false); }
  };

  const quickTimer = async (minutes: number): Promise<void> => {
    if (!onChange || busy || config.timers.length >= MAX_HOME_TIMERS) return;
    const durationMs = minutes * 60000;
    const timer: HomeTimer = {
      id: crypto.randomUUID(),
      label: ru ? (minutes === 25 ? "Фокус" : "Перерыв") : (minutes === 25 ? "Focus" : "Break"),
      durationMs,
      remainingMs: durationMs,
      endsAt: null,
      status: "idle"
    };
    setBusy(true); setError("");
    try { await onChange({ homeTime: { ...config, timers: [...config.timers, timerAction(timer, "start", Date.now())] } }); }
    catch { setError(ru ? "Не удалось сохранить таймер." : "Could not save timer."); }
    finally { setBusy(false); }
  };

  const elapsedSinceSample = uptime ? Math.max(0, currentMs - uptime.sampledAt) : 0;
  const pcUptimeMs = uptime ? uptime.pcUptimeMs + elapsedSinceSample : null;
  const appUptimeMs = uptime ? uptime.appUptimeMs + elapsedSinceSample : null;
  const longestSessionDurationMs = agentStats.longest ? Math.max(0, currentMs - agentStats.longest.startedAt) : null;
  const longestProviderLabel = agentStats.longest
    ? (PROVIDERS[agentStats.longest.provider]?.label ?? agentStats.longest.provider)
    : "";

  const worldClocksBlock = hasWorldClocks ? (
    <div className={`home-world-clocks${centered ? " home-world-clocks--inline" : ""}`} aria-label={ru ? "Часовые пояса" : "Time zones"}>
      {config.clocks.slice(1).map(clock => {
        const value = formatHomeClock(clock, current, formatLocale, config);
        return (
          <article key={clock.id} title={value.date}>
            <small>{clock.label || zoneLabel(clock.timeZone)}</small>
            <time dateTime={current.toISOString()}>{value.time} {value.period}</time>
            <span>{value.date}</span>
          </article>
        );
      })}
    </div>
  ) : null;

  return (
    <ClockTile settings={settings} dashboard={hasRightPanel} centered={centered}>
      {onChange && (
        <>
          <input
            hidden
            ref={bgInputRef}
            type="file"
            accept="image/gif,image/png,image/webp"
            onChange={event => {
              const file = event.target.files?.[0];
              if (file) void importBackground(file);
            }}
          />
          <div className="clock-tile__hover-actions">
            <button
              type="button"
              className="clock-tile__hover-btn clock-tile__configure"
              onClick={onConfigure}
              aria-label={ru ? "Настроить часы и таймеры" : "Configure clocks and timers"}
              title={ru ? "Настройки часов" : "Clock settings"}
              aria-haspopup="dialog"
            >
              <UiIcon name="settings" size={16} />
            </button>
            {settings.homeClockWallpaper && (
              <button
                type="button"
                className="clock-tile__hover-btn clock-tile__remove-bg"
                disabled={busy}
                onClick={() => void clearBackground()}
                aria-label={ru ? "Убрать фон часов" : "Remove clock background"}
                title={ru ? "Убрать фон часов" : "Remove clock background"}
              >
                <UiIcon name="trash" size={16} />
              </button>
            )}
          </div>
          <button
            type="button"
            className="clock-tile__bg-pick"
            disabled={busy}
            onClick={() => bgInputRef.current?.click()}
            aria-label={ru ? "Сменить фон часов" : "Change clock background"}
            title={ru ? "Фон часов: GIF, WebP или PNG до 20 МБ" : "Clock background: GIF, WebP or PNG up to 20 MB"}
          >
            <UiIcon name="image-plus" size={15} />
            <span>{ru ? "Сменить фон · GIF / фото" : "Change background · GIF / photo"}</span>
          </button>
        </>
      )}

      <div className="clock-tile__primary">
        {(hasRightPanel || config.clocks[0].label || config.clocks[0].timeZone !== "local") && (
          <small>{config.clocks[0].label || zoneLabel(config.clocks[0].timeZone)}</small>
        )}
        <time className={`clock-tile__time ${config.showSeconds ? "clock-tile__time--seconds" : ""}`} dateTime={current.toISOString()}>
          {settings.homeClockFont === "pixel" ? <PixelDigits value={first.time} /> : first.time}
          {first.period && <small>{first.period}</small>}
        </time>
        {config.showDate && <span className="clock-tile__date">{first.date}</span>}
        {centered && worldClocksBlock}
      </div>

      {hasRightPanel && (
        <div className="clock-tile__details" data-wheel-owner="local" data-canvas-wheel-priority="local">
          {worldClocksBlock}

          {showStatsSection && (
            <div className="home-clock-stats" aria-label={ru ? "Статистика системы и агентов" : "System and agent stats"}>
              <div className="home-clock-stats__heading">
                <strong>{ru ? "Статистика" : "Stats"}</strong>
              </div>
              <div className="home-clock-stats__grid">
                {config.stats.pcUptime && (
                  <article className="home-clock-stat">
                    <small>{ru ? "Работа ПК" : "PC uptime"}</small>
                    <output>{pcUptimeMs !== null ? formatUptimeDuration(pcUptimeMs, ru) : "—"}</output>
                  </article>
                )}
                {config.stats.canvasUptime && (
                  <article className="home-clock-stat">
                    <small>{ru ? "CanvasTTY" : "CanvasTTY"}</small>
                    <output>{appUptimeMs !== null ? formatUptimeDuration(appUptimeMs, ru) : "—"}</output>
                  </article>
                )}
                {config.stats.activeAgents && (
                  <article className="home-clock-stat">
                    <small>{ru ? "Агенты" : "Agents"}</small>
                    <output>{agentStats.workingCount} / {agentStats.totalCount}</output>
                    <span>
                      {agentStats.workingCount > 0
                        ? (ru ? "сейчас работают" : "working now")
                        : agentStats.totalCount > 0
                          ? (ru ? "ожидают" : "idle")
                          : (ru ? "нет активных" : "none active")}
                    </span>
                  </article>
                )}
                {config.stats.longestAgentSession && (
                  agentStats.longest && onFocusSession ? (
                    <button
                      type="button"
                      className="home-clock-stat home-clock-stat--wide home-clock-stat--interactive"
                      onClick={() => onFocusSession(agentStats.longest!)}
                      title={`${longestProviderLabel}: ${agentStats.longest.title}`}
                    >
                      <small>{ru ? "Топ длинная сессия" : "Longest agent session"}</small>
                      <output>{longestSessionDurationMs !== null ? formatUptimeDuration(longestSessionDurationMs, ru) : "—"}</output>
                      <span>{longestProviderLabel} · {agentStats.longest.title}</span>
                    </button>
                  ) : (
                    <article className="home-clock-stat home-clock-stat--wide">
                      <small>{ru ? "Топ длинная сессия" : "Longest agent session"}</small>
                      <output>{longestSessionDurationMs !== null ? formatUptimeDuration(longestSessionDurationMs, ru) : "—"}</output>
                      <span>
                        {agentStats.longest
                          ? `${longestProviderLabel} · ${agentStats.longest.title}`
                          : (ru ? "Нет сессий агентов" : "No agent sessions")}
                      </span>
                    </article>
                  )
                )}
              </div>
            </div>
          )}

          {showTimersSection && (
            <>
              <div className="home-timers__heading">
                <strong>{ru ? "Таймеры" : "Timers"}</strong>
                {onChange && (
                  <div className="home-timers__presets" aria-label={ru ? "Быстрый запуск" : "Quick start"}>
                    {[5, 25].map(minutes => (
                      <button
                        key={minutes}
                        type="button"
                        disabled={busy || config.timers.length >= MAX_HOME_TIMERS}
                        onClick={() => void quickTimer(minutes)}
                      >
                        + {minutes} {ru ? "мин" : "min"}
                      </button>
                    ))}
                  </div>
                )}
              </div>
              {config.timers.length > 0 && (
                <div className="home-timers" aria-label={ru ? "Таймеры" : "Timers"}>
                  {config.timers.map((timer, index) => {
                    const remaining = timerRemaining(timer, currentMs);
                    const done = timer.status === "running" && remaining === 0;
                    const running = timer.status === "running" && !done;
                    const title = timer.label || `${ru ? "Таймер" : "Timer"} ${index + 1}`;
                    return (
                      <article key={timer.id} data-timer-id={timer.id} data-timer-status={done ? "done" : timer.status}>
                        <progress className="home-timers__progress" max={timer.durationMs} value={timer.durationMs - remaining} aria-label={`${title}: ${ru ? "прогресс" : "progress"}`} />
                        <div>
                          <strong>{title}</strong>
                          <output aria-label={title}>{formatTimer(remaining)}</output>
                          <small role={done ? "status" : undefined}>
                            {done ? (ru ? "Готово" : "Done") : timer.status === "paused" ? (ru ? "Пауза" : "Paused") : running ? (ru ? "Идёт отсчёт" : "Running") : (ru ? "Готов к запуску" : "Ready")}
                          </small>
                        </div>
                        {onChange && (
                          <div className="home-timers__actions">
                            <button type="button" disabled={busy} className="home-timers__start" onClick={() => void changeTimer(timer, running ? "pause" : "start")} aria-label={`${running ? (ru ? "Пауза" : "Pause") : (ru ? "Запустить" : "Start")} ${title}`}>
                              {running ? (ru ? "Ⅱ Пауза" : "Ⅱ Pause") : done ? (ru ? "↻ Ещё раз" : "↻ Again") : (ru ? "▶ Старт" : "▶ Start")}
                            </button>
                            <button type="button" disabled={busy} onClick={() => void changeTimer(timer, "reset")} aria-label={`${ru ? "Сбросить" : "Reset"} ${title}`}>↺</button>
                            <button type="button" disabled={busy} onClick={() => void changeTimer(timer, "remove")} aria-label={`${ru ? "Удалить" : "Remove"} ${title}`}>×</button>
                          </div>
                        )}
                      </article>
                    );
                  })}
                </div>
              )}
            </>
          )}
        </div>
      )}

      {error && <span role="alert" className="clock-tile__error">{error}</span>}
    </ClockTile>
  );
}
