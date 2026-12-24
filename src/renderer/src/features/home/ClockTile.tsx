import type { CSSProperties, ReactNode } from "react";
import type { AppSettings } from "../../../../shared/contracts";
import { WallpaperView } from "../skins/WallpaperView";

type ClockBackground = Pick<AppSettings, "homeClockBackgroundBrightness" | "homeClockBackgroundContrast">;

export function clockBackgroundFilter(settings: ClockBackground): string | undefined {
  const brightness = settings.homeClockBackgroundBrightness ?? 100;
  const contrast = settings.homeClockBackgroundContrast ?? 100;
  return brightness === 100 && contrast === 100 ? undefined : `brightness(${brightness}%) contrast(${contrast}%)`;
}

export function ClockTile({ settings, dashboard, centered, children }: {
  settings: Pick<AppSettings, "homeClockFont" | "homeClockWallpaper"> & ClockBackground;
  dashboard?: boolean;
  centered?: boolean;
  children: ReactNode;
}): React.JSX.Element {
  const classes = ["tile", "clock-tile", `clock-font--${settings.homeClockFont ?? "mono"}`];
  if (settings.homeClockWallpaper) classes.push("clock-tile--wallpaper");
  if (dashboard) classes.push("clock-tile--dashboard");
  if (centered) classes.push("clock-tile--centered");
  const style = { "--clock-background-filter": clockBackgroundFilter(settings) } as CSSProperties;
  return <section className={classes.join(" ")} style={style}>
    <WallpaperView id={settings.homeClockWallpaper} className="clock-tile__background" clock />
    {children}
  </section>;
}
