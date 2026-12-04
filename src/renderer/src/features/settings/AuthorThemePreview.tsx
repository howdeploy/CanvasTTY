import { useEffect, useState, type ReactNode } from "react";
import type { AuthorThemeSummary, AuthorThemeWallpaperSlot, LocaleId, TerminalBorderSkinId } from "../../../../shared/contracts";
import { inspectSkinMedia, SKIN_MEDIA_MIME, type SkinMediaInfo } from "../../../../shared/skinMedia";
import { t } from "../../lib/i18n";
import { SkinMediaView } from "../skins/SkinMediaView";
import { Segmented } from "./SettingsControls";

type PreviewSlot = AuthorThemeWallpaperSlot | "terminal";

export function AuthorThemePreview({ skin, locale, paused, readOnly, children }: {
  locale: LocaleId;
  paused: boolean;
  readOnly: boolean;
  skin: TerminalBorderSkinId;
  children: ReactNode;
}) {
  const [themes, setThemes] = useState<AuthorThemeSummary[] | null>(null);
  const [loadFailed, setLoadFailed] = useState(false);
  const [slot, setSlot] = useState<PreviewSlot>("terminal");
  const theme = themes?.find(item => item.skin === skin);
  const ru = locale === "ru";

  useEffect(() => {
    let active = true;
    void window.canvasTTY.authorThemes.list().then(
      items => { if (active) setThemes(items); },
      () => { if (active) setLoadFailed(true); }
    );
    return () => { active = false; };
  }, []);

  if (!theme) return <>{children}{loadFailed && <p role="alert">{t(locale, "authorThemesLoadFailed")}</p>}</>;

  return <div className="theme-preview">
    <AuthorThemeApply theme={theme} locale={locale} readOnly={readOnly} />
    <Segmented value={slot} options={[
      ["terminal", ru ? "Терминал" : "Terminal"], ["canvas", ru ? "Холст" : "Canvas"],
      ["avatar", ru ? "Аватар" : "Avatar"], ["clock", ru ? "Часы" : "Clock"]
    ]} onChange={value => setSlot(value as PreviewSlot)} />
    {slot === "terminal" ? children :
      <ThemeWallpaperPreview key={slot} id={theme.id} slot={slot} paused={paused} locale={locale} />}
    {readOnly && <p className="setting-group__description">{ru ? "В общем холсте для применения темы нужно разрешение на управление." : "Host control is required to apply themes on the shared canvas."}</p>}

  </div>;
}

export function AuthorThemeApply({ theme, locale, readOnly }: { theme: AuthorThemeSummary; locale: LocaleId; readOnly: boolean }) {
  const [applying, setApplying] = useState(false);
  const [result, setResult] = useState<"success" | "failed" | null>(null);
  async function apply(id: string): Promise<void> {
    setApplying(true);
    setResult(null);
    try {
      await window.canvasTTY.authorThemes.apply(id);
      setResult("success");
    } catch {
      setResult("failed");
    } finally {
      setApplying(false);
    }
  }

  return <>
    <div className="theme-preview__apply">
      <button type="button" className="setting-inline-action" disabled={applying || readOnly}
        onClick={() => void apply(theme.id)}>
        {t(locale, applying ? "authorThemeApplying" : "authorThemeApply")}
      </button>
    </div>
    {result && <p role={result === "failed" ? "alert" : "status"} className="setting-group__description">
      {t(locale, result === "failed" ? "authorThemeApplyFailed" : "authorThemeApplied")}
    </p>}
  </>;
}

function ThemeWallpaperPreview({ id, slot, locale, paused }: {
  id: string;
  slot: AuthorThemeWallpaperSlot;
  locale: LocaleId;
  paused: boolean;
}) {
  const [asset, setAsset] = useState<{ url: string; media: SkinMediaInfo } | null>(null);
  const [failed, setFailed] = useState(false);
  useEffect(() => {
    let active = true;
    let url: string | undefined;
    void window.canvasTTY.authorThemes.preview(id, slot).then(bytes => {
      if (!active) return;
      const mediaBytes = new Uint8Array(bytes);
      const media = inspectSkinMedia(mediaBytes);
      url = URL.createObjectURL(new Blob([mediaBytes], { type: SKIN_MEDIA_MIME[media.format] }));
      setAsset({ url, media });
    }).catch(() => { if (active) setFailed(true); });
    return () => { active = false; if (url) URL.revokeObjectURL(url); };
  }, [id, slot]);
  if (failed) return <p role="alert">{locale === "ru" ? "Предпросмотр недоступен." : "Preview unavailable."}</p>;
  if (!asset) return <p role="status">{locale === "ru" ? "Загружаем предпросмотр…" : "Loading preview…"}</p>;
  return <SkinMediaView src={asset.url} media={asset.media} className="theme-preview__wallpaper"
    paused={paused} onError={() => setFailed(true)} />;
}
