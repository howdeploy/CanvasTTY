import { useRef, useState } from "react";
import type { AppSettings } from "../../../../shared/contracts";
import { normalizeHomeTime } from "../../../../shared/homeTime";
import { t } from "../../lib/i18n";
import { Segmented, SettingGroup, SettingSlider, SlToggleSwitch } from "../settings/SettingsControls";
import { ClockTile } from "./ClockTile";
import { PixelDigits } from "./PixelDigits";
import "./homeTime.css";

interface ClockAppearanceProps {
  settings: AppSettings;
  onChange(patch: Partial<AppSettings>): Promise<void>;
}

type ClockStyle = Pick<AppSettings, "homeClockFont" | "homeClockBackgroundBrightness" | "homeClockBackgroundContrast">;

export function ClockAppearanceControls({ settings, onChange }: ClockAppearanceProps): React.JSX.Element {
  const ru = settings.locale === "ru";
  const [preview, setPreview] = useState<ClockStyle>({});
  const [failed, setFailed] = useState(false);
  const pending = useRef<ClockStyle | null>(null);
  const saving = useRef(false);
  const style = { ...settings, ...preview };

  const change = async (patch: ClockStyle): Promise<void> => {
    setPreview(current => ({ ...current, ...patch }));
    pending.current = { ...pending.current, ...patch };
    if (saving.current) return;
    saving.current = true;
    setFailed(false);
    // Keep the latest slider positions while the previous write is in flight.
    while (pending.current) {
      const next = pending.current;
      pending.current = null;
      try { await onChange(next); }
      catch { setFailed(true); }
    }
    saving.current = false;
    setPreview({});
  };

  return <div className="clock-appearance">
    <SettingGroup label={ru ? "Шрифт часов" : "Clock font"}>
      <Segmented value={style.homeClockFont ?? "mono"}
        options={[["mono", ru ? "Моно" : "Mono"], ["sans", "Sans"], ["serif", "Serif"], ["pixel", ru ? "Пиксельный" : "Pixel"]]}
        onChange={value => void change({ homeClockFont: value as AppSettings["homeClockFont"] })} />
    </SettingGroup>
    <div className="clock-appearance__preview" aria-hidden="true">
      <ClockTile settings={style}>
        <span className="clock-tile__time">{style.homeClockFont === "pixel" ? <PixelDigits value="12:34" /> : "12:34"}</span>
      </ClockTile>
    </div>
    {([
      ["homeClockBackgroundBrightness", ru ? "Яркость фона часов" : "Clock background brightness", 10, 100],
      ["homeClockBackgroundContrast", ru ? "Контраст фона часов" : "Clock background contrast", 0, 200]
    ] as const).map(([key, label, min, max]) => (
      <SettingGroup key={key} label={label}>
        <SettingSlider min={min} max={max} step={5} ariaLabel={label} disabled={!settings.homeClockWallpaper}
          value={style[key] ?? 100} output={`${style[key] ?? 100}%`}
          onChange={value => void change({ [key]: value })} />
      </SettingGroup>
    ))}
    {!settings.homeClockWallpaper && <small>{ru ? "Выберите изображение для настройки фона часов." : "Choose an image to adjust the clock background."}</small>}
    {failed && <p role="alert">{ru ? "Не удалось сохранить оформление часов." : "Could not save the clock appearance."}</p>}
  </div>;
}

export function HomeClockAppearance({ settings, onChange }: ClockAppearanceProps): React.JSX.Element {
  const ru = settings.locale === "ru";
  const homeTime = normalizeHomeTime(settings.homeTime);
  const wallpaperInput = useRef<HTMLInputElement>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  const importBackground = async (file: File): Promise<void> => {
    if (busy) return;
    setBusy(true); setError("");
    try {
      const { installClockBackground } = await import("./avatarMedia");
      const saved = await installClockBackground(file);
      try { await onChange({ homeClockWallpaper: saved.id }); }
      catch {
        await window.canvasTTY.wallpapers.remove(saved.id).catch(() => undefined);
        setError(ru ? "Не удалось сохранить фон часов." : "Could not save the clock background.");
      }
    } catch { setError(ru ? "Выберите GIF, PNG или WebP до 20 МБ." : "Choose a GIF, PNG or WebP up to 20 MB."); }
    finally { setBusy(false); if (wallpaperInput.current) wallpaperInput.current.value = ""; }
  };
  return <>
    <SettingGroup label={t(settings.locale, "homeClockDesign")}>
      <Segmented value={settings.homeClockDesign ?? "classic"}
        options={[["classic", ru ? "Старый" : "Classic"], ["new", ru ? "Новый" : "New"]]}
        onChange={value => void onChange({ homeClockDesign: value === "new" ? "new" : "classic" })} />
    </SettingGroup>
    {settings.homeClockDesign === "new" && <>
      <SettingGroup label={ru ? "Поставить часы по центру" : "Center the clock"}>
        <SlToggleSwitch
          checked={homeTime.centerClock}
          ariaLabel={ru ? "Поставить часы по центру" : "Center the clock"}
          onChange={checked => void onChange({ homeTime: { ...homeTime, centerClock: checked } })}
        />
      </SettingGroup>
      <SettingGroup label={ru ? "Показывать таймеры" : "Show timers"}>
        <SlToggleSwitch
          checked={homeTime.showTimers}
          ariaLabel={ru ? "Показывать таймеры" : "Show timers"}
          onChange={checked => void onChange({
            homeTime: {
              ...homeTime,
              showTimers: checked,
              ...(checked ? { centerClock: false } : {})
            }
          })}
        />
      </SettingGroup>
    </>}
    <SettingGroup label={ru ? "Фон часов" : "Clock background"}>
      <div className="settings-inline-controls">
        <input hidden ref={wallpaperInput} type="file" accept="image/gif,image/png,image/webp"
          onChange={event => { const file = event.target.files?.[0]; if (file) void importBackground(file); }} />
        <button className="setting-inline-action" type="button" disabled={busy} onClick={() => wallpaperInput.current?.click()}>
          {ru ? "Выбрать изображение" : "Choose image"}
        </button>
        <button className="setting-inline-action" type="button" disabled={busy || !settings.homeClockWallpaper}
          onClick={() => void onChange({ homeClockWallpaper: null })}>{ru ? "Сбросить" : "Reset"}</button>
      </div>
      {error && <p role="alert">{error}</p>}
    </SettingGroup>
    <ClockAppearanceControls settings={settings} onChange={onChange} />
    <SettingGroup label={ru ? "Фон аватарки" : "Avatar background"}>
      <div className="settings-inline-controls">
        <button className="setting-inline-action" type="button" disabled={!settings.homeAvatarWallpaper}
          onClick={() => void onChange({ homeAvatarWallpaper: null })}>{ru ? "Сбросить" : "Reset"}</button>
      </div>
    </SettingGroup>
  </>;
}
