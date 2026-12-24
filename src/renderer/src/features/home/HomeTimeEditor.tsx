import { useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import {
  MAX_HOME_CLOCKS,
  MAX_HOME_TIMERS,
  MAX_TIMER_MS,
  formatTimer,
  normalizeHomeTime,
  validTimeZone,
  type HomeClockRightPanel,
  type HomeTimeSettings
} from "../../../../shared/homeTime";
import type { AppSettings } from "../../../../shared/contracts";
import { useModalPresence } from "../../lib/useModalPresence";
import { Segmented, SlToggleSwitch } from "../settings/SettingsControls";
import { ClockAppearanceControls } from "./HomeClockAppearance";

function availableZones(): string[] {
  try { return Intl.supportedValuesOf("timeZone"); }
  catch { return ["UTC", "Europe/Moscow", "Europe/London", "Asia/Dubai", "Asia/Tokyo", "America/New_York", "America/Los_Angeles"]; }
}
const ZONES = availableZones();

function TimeZoneInput({ value, ru, onChange }: {
  value: string;
  ru: boolean;
  onChange(zone: string): void;
}): React.JSX.Element {
  const [incomplete, setIncomplete] = useState<string | null>(null);
  return (
    <label>
      {ru ? "Часовой пояс" : "Time zone"}
      <input
        list="home-time-zones"
        value={incomplete ?? value}
        aria-invalid={incomplete !== null}
        onChange={event => {
          const zone = event.currentTarget.value;
          if (!validTimeZone(zone)) {
            setIncomplete(zone);
            return;
          }
          setIncomplete(null);
          onChange(zone);
        }}
      />
      {incomplete !== null && <small role="alert">{ru ? "Выберите существующий часовой пояс." : "Choose a valid time zone."}</small>}
    </label>
  );
}

export default function HomeTimeEditor({ settings, open, onChange, onClose, onPresenceChange }: {
  settings: AppSettings;
  open: boolean;
  onChange(patch: Partial<AppSettings>): Promise<void>;
  onClose(): void;
  onPresenceChange(present: boolean): void;
}): React.JSX.Element {
  const ru = settings.locale === "ru";
  const [draft, setDraft] = useState<HomeTimeSettings>(() => normalizeHomeTime(settings.homeTime));
  const savedTime = useRef(draft);
  const { timers } = normalizeHomeTime(settings.homeTime);
  const [editingTimerId, setEditingTimerId] = useState<string | null>(null);
  const [label, setLabel] = useState("");
  const [minutes, setMinutes] = useState("25"), [seconds, setSeconds] = useState("0");
  const [error, setError] = useState(""), [busy, setBusy] = useState(false);
  const dialog = useRef<HTMLDialogElement>(null);
  const editRevision = useRef(0);

  useLayoutEffect(() => {
    const element = dialog.current;
    if (open && element && !element.open) element.showModal();
    return () => { editRevision.current++; };
  }, [open]);

  useModalPresence(open, () => [dialog.current], (present) => {
    if (!present && dialog.current?.open) dialog.current.close();
    onPresenceChange(present);
  });

  const updateTime = (next: HomeTimeSettings): void => {
    const revision = ++editRevision.current;
    setDraft(next);
    setError("");
    void onChange({ homeClockDesign: "new", homeTime: { ...next, timers } }).then(() => {
      savedTime.current = next;
    }).catch(() => {
      if (editRevision.current !== revision) return;
      setDraft(savedTime.current);
      setError(ru ? "Не удалось сохранить настройки часов." : "Could not save clock settings.");
    });
  };

  const addTimer = async (): Promise<void> => {
    const ms = (Number(minutes) * 60 + Number(seconds)) * 1000;
    if (!Number.isInteger(Number(minutes)) || Number(minutes) < 0 || !Number.isInteger(Number(seconds)) || Number(seconds) < 0 || Number(seconds) > 59 || ms < 1000 || ms > MAX_TIMER_MS) {
      setError(ru ? "Длительность: от 1 секунды до 7 дней; секунды от 0 до 59." : "Duration: 1 second to 7 days; seconds 0–59.");
      return;
    }
    if (!editingTimerId && timers.length >= MAX_HOME_TIMERS) return;
    editRevision.current++;
    setBusy(true); setError("");
    try {
      const timer = {
        id: editingTimerId ?? crypto.randomUUID(),
        label: label.trim().slice(0, 48),
        durationMs: ms,
        remainingMs: ms,
        endsAt: null,
        status: "idle" as const
      };
      const nextTimers = editingTimerId
        ? timers.map(t => t.id === editingTimerId ? timer : t)
        : [...timers, timer];
      const nextRightPanel: HomeClockRightPanel = draft.rightPanel === "stats" ? "both" : draft.rightPanel;
      const nextDraft: HomeTimeSettings = {
        ...draft,
        showTimers: true,
        centerClock: false,
        rightPanel: nextRightPanel,
        timers: nextTimers
      };
      await onChange({ homeClockDesign: "new", homeTime: nextDraft });
      savedTime.current = nextDraft;
      setDraft(nextDraft);
      setLabel("");
      setEditingTimerId(null);
    } catch {
      setError(ru ? "Не удалось добавить таймер." : "Could not add timer.");
    } finally {
      setBusy(false);
    }
  };

  return createPortal(
    <dialog
      ref={dialog}
      className={`home-time-editor${open ? "" : " home-time-editor--closing"}`}
      role="dialog"
      aria-labelledby="home-time-title"
      onCancel={(event) => { event.preventDefault(); if (open) onClose(); }}
      onPointerDown={event => event.stopPropagation()}
      onKeyDown={event => event.stopPropagation()}
    >
      <header>
        <div>
          <small>{ru ? "Настройки · Home" : "Settings · Home"}</small>
          <h2 id="home-time-title">{ru ? "Настройки часов" : "Clock settings"}</h2>
        </div>
        <button type="button" disabled={!open} onClick={onClose} aria-label={ru ? "Закрыть" : "Close"}>×</button>
      </header>

      <fieldset disabled={busy || !open}>
        <section className="home-time-editor__section">
          <h3>{ru ? "Отображение и компоновка" : "Display & layout"}</h3>
          <div className="home-time-editor__options">
            <label className="home-time-editor__toggle-row">
              <span>{ru ? "12-часовой формат" : "12-hour format"}</span>
              <SlToggleSwitch
                checked={draft.hour12}
                ariaLabel={ru ? "12-часовой формат" : "12-hour format"}
                onChange={checked => updateTime({ ...draft, hour12: checked })}
              />
            </label>
            <label className="home-time-editor__toggle-row">
              <span>{ru ? "Показывать секунды" : "Show seconds"}</span>
              <SlToggleSwitch
                checked={draft.showSeconds}
                ariaLabel={ru ? "Показывать секунды" : "Show seconds"}
                onChange={checked => updateTime({ ...draft, showSeconds: checked })}
              />
            </label>
            <label className="home-time-editor__toggle-row">
              <span>{ru ? "Показывать дату" : "Show date"}</span>
              <SlToggleSwitch
                checked={draft.showDate}
                ariaLabel={ru ? "Показывать дату" : "Show date"}
                onChange={checked => updateTime({ ...draft, showDate: checked })}
              />
            </label>
            <label className="home-time-editor__toggle-row">
              <span>
                <strong>{ru ? "Поставить часы по центру" : "Center the clock"}</strong>
                <small>{ru ? "Скрывает правую колонку и центрирует циферблат" : "Hides the right panel and centers the clock face"}</small>
              </span>
              <SlToggleSwitch
                checked={draft.centerClock}
                ariaLabel={ru ? "Поставить часы по центру" : "Center the clock"}
                onChange={checked => updateTime({ ...draft, centerClock: checked })}
              />
            </label>
            <label className="home-time-editor__toggle-row">
              <span>
                <strong>{ru ? "Показывать таймеры" : "Show timers"}</strong>
                <small>{ru ? "Включает блок таймеров справа и добавление новых таймеров ниже" : "Enables the timers panel on the right and adding timers below"}</small>
              </span>
              <SlToggleSwitch
                checked={draft.showTimers}
                ariaLabel={ru ? "Показывать таймеры" : "Show timers"}
                onChange={checked => updateTime({
                  ...draft,
                  showTimers: checked,
                  ...(checked ? {
                    centerClock: false,
                    rightPanel: draft.rightPanel === "stats" ? "both" : draft.rightPanel
                  } : {})
                })}
              />
            </label>
          </div>

          <ClockAppearanceControls settings={settings} onChange={onChange} />
        </section>

        {!draft.centerClock && (
          <section className="home-time-editor__section">
            <h3>{ru ? "Правая панель" : "Right panel"}</h3>
            <div className="home-time-editor__inline-setting">
              <span>{ru ? "Что показывать справа" : "Show on the right"}</span>
              <Segmented
                value={draft.rightPanel}
                options={[
                  ["timers", ru ? "Таймеры" : "Timers"],
                  ["stats", ru ? "Статистика" : "Stats"],
                  ["both", ru ? "Оба" : "Both"]
                ]}
                onChange={value => {
                  const rightPanel = value as HomeClockRightPanel;
                  updateTime({
                    ...draft,
                    rightPanel,
                    ...(rightPanel === "timers" || rightPanel === "both" ? { showTimers: true } : {})
                  });
                }}
              />
            </div>

            {draft.rightPanel !== "timers" && (
              <div className="home-time-editor__stats-options">
                <label className="home-time-editor__toggle-row">
                  <span>{ru ? "Время работы ПК" : "PC uptime"}</span>
                  <SlToggleSwitch
                    checked={draft.stats.pcUptime}
                    ariaLabel={ru ? "Время работы ПК" : "PC uptime"}
                    onChange={checked => updateTime({ ...draft, stats: { ...draft.stats, pcUptime: checked } })}
                  />
                </label>
                <label className="home-time-editor__toggle-row">
                  <span>{ru ? "Время работы CanvasTTY" : "CanvasTTY uptime"}</span>
                  <SlToggleSwitch
                    checked={draft.stats.canvasUptime}
                    ariaLabel={ru ? "Время работы CanvasTTY" : "CanvasTTY uptime"}
                    onChange={checked => updateTime({ ...draft, stats: { ...draft.stats, canvasUptime: checked } })}
                  />
                </label>
                <label className="home-time-editor__toggle-row">
                  <span>{ru ? "Топ длинная сессия агента" : "Longest agent session"}</span>
                  <SlToggleSwitch
                    checked={draft.stats.longestAgentSession}
                    ariaLabel={ru ? "Топ длинная сессия агента" : "Longest agent session"}
                    onChange={checked => updateTime({ ...draft, stats: { ...draft.stats, longestAgentSession: checked } })}
                  />
                </label>
                <label className="home-time-editor__toggle-row">
                  <span>{ru ? "Активные агенты" : "Active agents"}</span>
                  <SlToggleSwitch
                    checked={draft.stats.activeAgents}
                    ariaLabel={ru ? "Активные агенты" : "Active agents"}
                    onChange={checked => updateTime({ ...draft, stats: { ...draft.stats, activeAgents: checked } })}
                  />
                </label>
              </div>
            )}
          </section>
        )}

        <hr />

        <section className="home-time-editor__section">
          <h3>{ru ? "Часовые пояса" : "Time zones"}</h3>
          <p>{ru ? "До 6 часовых поясов. Первые часы — основные. Переходы на летнее время учитываются автоматически." : "Up to 6 zones. First clock is primary. Regional daylight saving rules apply."}</p>
          <div className="home-time-editor__clocks">
            {draft.clocks.map((clock, index) => (
              <div className="home-time-editor__clock" key={clock.id}>
                <label>
                  {ru ? "Название часов" : "Clock label"}
                  <input
                    maxLength={48}
                    value={clock.label}
                    placeholder={ru ? "Например, команда" : "e.g. Team"}
                    onChange={e => updateTime({ ...draft, clocks: draft.clocks.map(c => c.id === clock.id ? { ...c, label: e.target.value } : c) })}
                  />
                </label>
                <TimeZoneInput
                  value={clock.timeZone}
                  ru={ru}
                  onChange={timeZone => updateTime({ ...draft, clocks: draft.clocks.map(c => c.id === clock.id ? { ...c, timeZone } : c) })}
                />
                <button
                  type="button"
                  disabled={draft.clocks.length === 1}
                  onClick={() => updateTime({ ...draft, clocks: draft.clocks.filter(c => c.id !== clock.id) })}
                  aria-label={`${ru ? "Удалить часы" : "Remove clock"} ${index + 1}`}
                >
                  ×
                </button>
              </div>
            ))}
          </div>
          <datalist id="home-time-zones">
            <option value="local">{ru ? "Системный часовой пояс" : "System time zone"}</option>
            <option value="UTC" />
            {ZONES.map(zone => <option key={zone} value={zone} />)}
          </datalist>
          <button
            type="button"
            disabled={draft.clocks.length >= MAX_HOME_CLOCKS}
            onClick={() => updateTime({ ...draft, clocks: [...draft.clocks, { id: crypto.randomUUID(), label: "", timeZone: "UTC" }] })}
          >
            {ru ? "+ Часовой пояс" : "+ Time zone"}
          </button>
        </section>

        {draft.showTimers && (
          <>
            <hr />
            <section className="home-time-editor__section">
              <div className="home-time-editor__existing">
                {timers.map(timer => (
                  <button
                    key={timer.id}
                    type="button"
                    onClick={() => {
                      setEditingTimerId(timer.id);
                      setLabel(timer.label);
                      setMinutes(String(Math.floor(timer.durationMs / 60000)));
                      setSeconds(String(Math.floor(timer.durationMs / 1000) % 60));
                    }}
                  >
                    {timer.label || (ru ? "Таймер" : "Timer")} · {formatTimer(timer.durationMs)}
                  </button>
                ))}
              </div>
              <h3>{editingTimerId ? (ru ? "Изменить таймер" : "Edit timer") : (ru ? "Новый таймер" : "New timer")}</h3>
              <div className="home-time-editor__new-timer">
                <label>{ru ? "Название таймера" : "Timer label"}<input maxLength={48} value={label} onChange={e => setLabel(e.target.value)} /></label>
                <label>{ru ? "Минуты" : "Minutes"}<input type="number" min="0" max="10080" value={minutes} onChange={e => setMinutes(e.target.value)} /></label>
                <label>{ru ? "Секунды" : "Seconds"}<input type="number" min="0" max="59" value={seconds} onChange={e => setSeconds(e.target.value)} /></label>
              </div>
              <button
                type="button"
                disabled={!editingTimerId && timers.length >= MAX_HOME_TIMERS}
                onClick={() => void addTimer()}
              >
                {editingTimerId ? (ru ? "Сохранить таймер и сбросить отсчёт" : "Save and reset timer") : (ru ? "Добавить таймер" : "Add timer")}
              </button>
              {editingTimerId && (
                <button type="button" onClick={() => { setEditingTimerId(null); setLabel(""); }}>
                  {ru ? "Новый таймер" : "New timer"}
                </button>
              )}
              <small>{ru ? "До 8 таймеров. Запуск и пауза — на виджете. Отсчёт продолжается при закрытом приложении; завершение видно после открытия." : "Up to 8 timers. Start/pause on the widget. Countdown continues while the app is closed; completion is shown when reopened."}</small>
            </section>
          </>
        )}
      </fieldset>

      {error && <p role="alert">{error}</p>}
      <footer>
        <small>{ru ? "Живой фон часов можно менять прямо при наведении на виджет или в Оформление → Мастерская обоев и Home." : "Change the clock background directly on hover or in Appearance → Wallpaper and Home workshop."}</small>
      </footer>
    </dialog>,
    document.querySelector(".app") ?? document.body
  );
}
