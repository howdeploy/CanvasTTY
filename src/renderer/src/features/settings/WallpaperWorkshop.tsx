import { decodeSkinMedia as decodeMedia } from "../skins/decodeSkinMedia";
import { useEffect, useMemo, useState } from "react";
import type { AppSettings, ClockFont, WallpaperId, WallpaperRecipe, WallpaperSummary } from "../../../../shared/contracts";
import { SKIN_MEDIA_MIME, type SkinMediaInfo } from "../../../../shared/skinMedia";
import { DEFAULT_WALLPAPER_RECIPE, MAX_WALLPAPER_BYTES, MAX_WALLPAPER_PACKAGE_BYTES, validateWallpaperRecipe } from "../../../../shared/wallpaper";
import { clockBackgroundFilter } from "../home/ClockTile";
import { PixelDigits } from "../home/PixelDigits";
import { SkinMediaView } from "../skins/SkinMediaView";
import { useWallpaper } from "../skins/useWallpaper";
import { Segmented, SettingGroup, SettingSelect, SettingSlider } from "./SettingsControls";
import { generatePixelWallpaper } from "./pixelWallpaperGenerator";
import { wallpaperAgentPrompt } from "./wallpaperAgentPrompt";
import "./wallpaperWorkshop.css";

type Target = "canvas" | "avatar" | "clock";
interface Draft { bytes: Uint8Array; media: SkinMediaInfo; width: number; height: number }

export default function WallpaperWorkshop({ settings, onChange }: { settings: AppSettings; onChange(patch: Partial<AppSettings>): Promise<void> }): React.JSX.Element {
  const ru = settings.locale === "ru";
  const [items, setItems] = useState<WallpaperSummary[]>([]);
  const [selected, setSelected] = useState<WallpaperId | null>(null);
  const asset = useWallpaper(selected);
  const [draft, setDraft] = useState<Draft | null>(null);
  const defaultRecipe = { ...DEFAULT_WALLPAPER_RECIPE, clockFont: settings.homeClockFont ?? DEFAULT_WALLPAPER_RECIPE.clockFont };
  const [recipe, setRecipe] = useState<WallpaperRecipe>(defaultRecipe);
  const [name, setName] = useState(ru ? "Мои обои" : "My wallpaper");
  const [target, setTarget] = useState<Target>("canvas");
  const [busy, setBusy] = useState(false), [error, setError] = useState(""), [notice, setNotice] = useState("");
  const [seed, setSeed] = useState(42), [palette, setPalette] = useState<"night" | "forest" | "sunset">("night");
  const draftUrl = useMemo(() => draft ? URL.createObjectURL(new Blob([new Uint8Array(draft.bytes)], { type: SKIN_MEDIA_MIME[draft.media.format] })) : null, [draft]);
  useEffect(() => () => { if (draftUrl) URL.revokeObjectURL(draftUrl); }, [draftUrl]);
  useEffect(() => {
    let active = true;
    const refresh = (): void => { void window.canvasTTY.wallpapers.list().then(list => { if (active) setItems(list); }).catch(() => { if (active) setError(ru ? "Не удалось загрузить библиотеку." : "Cannot load library."); }); };
    refresh(); const stop = window.canvasTTY.wallpapers.onChanged(refresh);
    return () => { active = false; stop(); };
  }, [ru]);
  const run = async (action: () => Promise<void>): Promise<void> => {
    if (busy) return; setBusy(true); setError(""); setNotice("");
    try { await action(); } catch (e) { setError(e instanceof Error ? e.message : String(e)); } finally { setBusy(false); }
  };
  const importFile = async (file: File): Promise<void> => {
    const pack = file.name.toLowerCase().endsWith(".ctwallpaper");
    if (file.size > (pack ? MAX_WALLPAPER_PACKAGE_BYTES : MAX_WALLPAPER_BYTES)) throw new Error(ru ? "Файл слишком большой: медиа до 80 МБ, пакет до 113 МБ." : "Media: max 80 MB; package: max 113 MB.");
    const bytes = new Uint8Array(await file.arrayBuffer());
    let next = defaultRecipe, nextName = file.name.replace(/\.[^.]+$/, "");
    let mediaBytes = bytes;
    if (pack) {
      const data = JSON.parse(new TextDecoder().decode(bytes));
      if (data?.kind !== "canvastty-wallpaper" || data.schemaVersion !== 1 || typeof data.source?.base64 !== "string" || data.source.base64.length > Math.ceil(MAX_WALLPAPER_BYTES / 3) * 4) throw new Error("Invalid wallpaper package.");
      next = validateWallpaperRecipe(data.recipe); nextName = data.name;
      if (typeof nextName !== "string" || !nextName.trim() || nextName.length > 100) throw new Error("Invalid wallpaper name.");
      const binary = atob(data.source.base64); mediaBytes = Uint8Array.from(binary, char => char.charCodeAt(0));
    }
    const decoded = await decodeMedia(mediaBytes);
    setDraft(decoded); setSelected(null); setName(nextName.slice(0, 100)); setRecipe(next);
  };
  const original = items.find(item => item.id === selected);
  const dirty = Boolean(draft) || name !== original?.name || JSON.stringify(recipe) !== JSON.stringify(original?.recipe);
  const save = async (): Promise<WallpaperSummary> => {
    if (!dirty && original) return original;
    const data = draft ?? (selected ? await window.canvasTTY.wallpapers.read(selected).then(result => result && { bytes: result.bytes, width: result.summary.media.width!, height: result.summary.media.height! }) : null);
    if (!data) throw new Error(ru ? "Сначала загрузите файл или создайте фон." : "Import or generate a background first.");
    const saved = await window.canvasTTY.wallpapers.install({ name, bytes: data.bytes, width: data.width, height: data.height, recipe });
    setItems(await window.canvasTTY.wallpapers.list()); setDraft(null); setSelected(saved.id); setRecipe(saved.recipe); setName(saved.name);
    setNotice(ru ? "Сохранено в библиотеку CanvasTTY." : "Saved to the CanvasTTY library."); return saved;
  };
  const apply = async (destination: Target): Promise<void> => {
    const saved = await save();
    await onChange(destination === "canvas" ? { canvasBackground: saved.id, canvasBackgroundPaused: false }
      : destination === "avatar" ? { homeAvatarWallpaper: saved.id }
      : { homeClockDesign: "new", homeClockWallpaper: saved.id, homeClockFont: saved.recipe.clockFont });
  };
  const src = draftUrl ?? asset?.src, media = draft?.media ?? asset?.summary.media;
  const set = (patch: Partial<WallpaperRecipe>): void => setRecipe(current => ({ ...current, ...patch }));
  const download = async (): Promise<void> => {
    const saved = await save(); const bytes = await window.canvasTTY.wallpapers.export(saved.id);
    const url = URL.createObjectURL(new Blob([new Uint8Array(bytes)], { type: "application/json" }));
    const link = document.createElement("a"); link.href = url; link.download = `${saved.name.replace(/[^\p{L}\p{N}_-]/gu, "_") || "wallpaper"}.ctwallpaper`; link.click();
    setTimeout(() => URL.revokeObjectURL(url), 1000);
  };

  return (
    <section className="wallpaper-workshop" aria-label={ru ? "Мастерская оформления" : "Appearance workshop"}>
      <p className="setting-group__description">{ru ? "Свои MP4/WebM, GIF, WebP и PNG — без набора из десяти рамок. Оригинал копируется в профиль; кадрирование хранится отдельно." : "Import MP4/WebM, GIF, WebP and PNG independently. Originals are copied into your profile; framing is saved separately."}</p>
      <fieldset disabled={busy}>
        <div className="wallpaper-workshop__row">
          <label className="setting-inline-action wallpaper-workshop__file-btn">
            {ru ? "Загрузить медиа или .ctwallpaper" : "Import media or .ctwallpaper"}
            <input type="file" accept=".mp4,.webm,.gif,.webp,.png,.apng,.ctwallpaper" onChange={event => { const file = event.target.files?.[0]; event.target.value = ""; if (file) void run(() => importFile(file)); }} />
          </label>
          <SettingSelect
            ariaLabel={ru ? "Библиотека" : "Library"}
            value={selected ?? ""}
            onChange={(value) => {
              const item = items.find(v => v.id === value);
              setDraft(null);
              setSelected(item?.id ?? null);
              if (item) { setName(item.name); setRecipe(item.recipe); }
            }}
          >
            <option value="">{ru ? "Новые обои" : "New wallpaper"}</option>
            {items.map(item => <option key={item.id} value={item.id}>{item.name} · {item.media.width}×{item.media.height} · {item.media.format}</option>)}
          </SettingSelect>
        </div>

        <div className="wallpaper-workshop__row">
          <input
            className="setting-input"
            aria-label={ru ? "Название" : "Name"}
            placeholder={ru ? "Название обоев" : "Wallpaper name"}
            value={name}
            maxLength={100}
            onChange={e => setName(e.target.value)}
          />
          <Segmented
            value={target}
            options={[
              ["canvas", "Canvas"],
              ["avatar", ru ? "Home · аватарка" : "Home · avatar"],
              ["clock", ru ? "Home · часы" : "Home · clock"]
            ]}
            onChange={(value) => setTarget(value as Target)}
          />
        </div>

        <div className={`wallpaper-workshop__preview wallpaper-workshop__preview--${target}`} style={{ aspectRatio: target === "avatar" ? "1" : target === "clock" ? "3" : `${recipe.width}/${recipe.height}` }}>
          {src && media && <SkinMediaView key={src} src={src} media={media} className="wallpaper-view" errorLabel={ru ? "Не удалось воспроизвести файл." : "Cannot play this file."} style={{
            "--wallpaper-fit": recipe.fit, "--wallpaper-position": `${recipe.x}% ${recipe.y}%`,
            imageRendering: recipe.pixelated ? "pixelated" : "auto",
            filter: target === "clock" ? clockBackgroundFilter(settings) : undefined
          } as React.CSSProperties} />}
          {target === "clock" && <div className={`wallpaper-clock-preview clock-font--${recipe.clockFont}`} style={{ background: `rgb(0 0 0 / ${recipe.dim})` }}>{recipe.clockFont === "pixel" ? <PixelDigits value="12:34" /> : "12:34"}</div>}
        </div>
        <small className="setting-group__description">{media ? `${ru ? "Исходник" : "Source"}: ${media.width} × ${media.height} · ${media.format.toUpperCase()}` : (ru ? "Выберите свой файл или генератор ниже." : "Choose a file or use the generator below.")}</small>
        {media?.width && media?.height && (recipe.width > media.width || recipe.height > media.height) && <small className="setting-group__description">{ru ? "Превью увеличивает исходник; дополнительных деталей от этого не появится." : "The source is enlarged; this does not add detail."}</small>}

        <SettingGroup
          label={ru ? "Холст / пропорции превью" : "Preview canvas / aspect"}
          description={ru ? "Холст задаёт пропорции превью и размер генератора. На рабочем поле обои подстраиваются под окно." : "Sets preview aspect and generator size. Wallpaper adapts to the window without transcoding."}
        >
          <SettingSelect
            ariaLabel={ru ? "Холст / пропорции превью" : "Preview canvas / aspect"}
            value={`${recipe.width}x${recipe.height}`}
            onChange={(value) => { const [width, height] = value.split("x").map(Number); set({ width, height }); }}
          >
            {[[1920,1080],[2560,1440],[3840,2160],[1920,1200],[2560,1080],[1080,1920],[512,512],[1440,480], [recipe.width,recipe.height]]
              .filter((v,i,a) => a.findIndex(w => w[0] === v[0] && w[1] === v[1]) === i)
              .map(([w,h]) => <option key={`${w}x${h}`} value={`${w}x${h}`}>{w} × {h}</option>)}
          </SettingSelect>
        </SettingGroup>

        <SettingGroup label={ru ? "Масштаб" : "Fit"}>
          <Segmented
            value={recipe.fit}
            options={[
              ["cover", ru ? "Заполнить с обрезкой" : "Fill / crop"],
              ["contain", ru ? "Показать целиком" : "Fit all"]
            ]}
            onChange={(value) => set({ fit: value as WallpaperRecipe["fit"] })}
          />
        </SettingGroup>

        {(["x", "y"] as const).map(axis => (
          <SettingGroup key={axis} label={`${ru ? "Положение кадра" : "Crop focus"} ${axis.toUpperCase()}`}>
            <SettingSlider
              min={0}
              max={100}
              value={recipe[axis]}
              output={`${recipe[axis]}%`}
              ariaLabel={`${ru ? "Положение кадра" : "Crop focus"} ${axis.toUpperCase()}`}
              onChange={(value) => set({ [axis]: value })}
            />
          </SettingGroup>
        ))}

        <SettingGroup label={ru ? "Чёткие пиксели" : "Crisp pixels"}>
          <Segmented
            value={recipe.pixelated ? "on" : "off"}
            options={[["on", ru ? "Вкл" : "On"], ["off", ru ? "Выкл" : "Off"]]}
            onChange={(value) => set({ pixelated: value === "on" })}
          />
        </SettingGroup>

        {target === "clock" && (
          <>
            <SettingGroup label={ru ? "Шрифт часов" : "Clock font"}>
              <Segmented
                value={recipe.clockFont}
                options={[["mono", "Mono"], ["sans", "Sans"], ["serif", "Serif"], ["pixel", "Pixel"]]}
                onChange={(value) => set({ clockFont: value as ClockFont })}
              />
            </SettingGroup>
            <SettingGroup label={ru ? "Затемнение под часами" : "Clock background dimming"}>
              <SettingSlider
                min={0}
                max={0.9}
                step={0.05}
                value={recipe.dim}
                output={`${Math.round(recipe.dim * 100)}%`}
                ariaLabel={ru ? "Затемнение под часами" : "Clock background dimming"}
                onChange={(value) => set({ dim: value })}
              />
            </SettingGroup>
          </>
        )}

        <div className="settings-inline-controls wallpaper-workshop__actions">
          <button className="setting-inline-action" type="button" disabled={!src} onClick={() => void run(async () => { await save(); })}>{ru ? "Сохранить в библиотеку" : "Save to library"}</button>
          <button className="setting-inline-action" type="button" disabled={!src} onClick={() => void run(() => apply(target))}>{ru ? "Сохранить и применить" : "Save and apply"}</button>
          <button className="setting-inline-action" type="button" disabled={!src} onClick={() => void run(download)}>{ru ? "Экспорт .ctwallpaper" : "Export .ctwallpaper"}</button>
          <button className="setting-inline-action" type="button" disabled={!selected} onClick={() => void run(async () => {
            if (!selected) return; await window.canvasTTY.wallpapers.remove(selected);
            await onChange({ ...(settings.canvasBackground === selected ? { canvasBackground: "none" as const } : {}), ...(settings.homeAvatarWallpaper === selected ? { homeAvatarWallpaper: null } : {}), ...(settings.homeClockWallpaper === selected ? { homeClockWallpaper: null } : {}) });
            setSelected(null); setDraft(null);
          })}>{ru ? "Удалить из библиотеки" : "Remove from library"}</button>
          <button className="setting-inline-action" type="button" onClick={() => { window.canvasTTY.clipboard.writeText(wallpaperAgentPrompt(settings.locale, target, recipe)); setNotice(ru ? "Задание агенту скопировано." : "Agent brief copied."); }}>{ru ? "Скопировать задание агенту" : "Copy agent brief"}</button>
        </div>

        <SettingGroup
          label={ru ? "Пиксельный генератор" : "Pixel generator"}
          layout="stacked"
          disclosure={{ expand: ru ? "Развернуть" : "Expand", collapse: ru ? "Свернуть" : "Collapse" }}
        >
          <div className="wallpaper-workshop__row">
            <input
              className="setting-input"
              type="number"
              aria-label="Seed"
              value={seed}
              onChange={e => setSeed(Number(e.target.value))}
            />
            <Segmented
              value={palette}
              options={[["night", ru ? "Ночь" : "Night"], ["forest", ru ? "Лес" : "Forest"], ["sunset", ru ? "Закат" : "Sunset"]]}
              onChange={(value) => setPalette(value as typeof palette)}
            />
            <button
              className="setting-inline-action"
              type="button"
              onClick={() => void run(async () => {
                const bytes = await generatePixelWallpaper(seed, palette, recipe.width, recipe.height);
                setDraft(await decodeMedia(bytes));
                setSelected(null);
                setName(`Pixel ${palette} ${seed}`);
                set({ pixelated: true });
              })}
            >{ru ? "Сгенерировать PNG" : "Generate PNG"}</button>
          </div>
        </SettingGroup>
      </fieldset>
      {busy && <p className="setting-group__description" role="status">{ru ? "Обработка…" : "Processing…"}</p>}
      {notice && <p className="setting-group__description" role="status">{notice}</p>}
      {error && <p className="settings-error" role="alert">{error}</p>}
    </section>
  );
}
