import { lazy, Suspense, useState } from "react";
import type { AppSettings, LocaleId, SessionSnapshot } from "../../../../shared/contracts";
import { UiIcon } from "../../components/UiIcon";
import { ClockTile } from "./ClockTile";
import { PixelDigits } from "./PixelDigits";
import "./homeTime.css";

const Dashboard = lazy(() => import("./ClockWidget"));
const HomeTimeEditor = lazy(() => import("./HomeTimeEditor"));

export function HomeClock({ locale, now, settings, sessions, onFocusSession, onChange, onEditorPresenceChange }: {
  locale: LocaleId;
  now: Date;
  settings: AppSettings;
  sessions?: SessionSnapshot[];
  onFocusSession?(session: SessionSnapshot): void;
  onEditorPresenceChange?(present: boolean): void;
  onChange?(patch: Partial<AppSettings>): Promise<void>;
}): React.JSX.Element {
  const [editing, setEditing] = useState(false);
  const [editorPresent, setEditorPresent] = useState(false);

  const configure = () => setEditing(true);

  return (
    <>
      {settings.homeClockDesign === "new" ? (
        <Suspense fallback={null}>
          <Dashboard
            locale={locale}
            now={now}
            settings={settings}
            sessions={sessions}
            onFocusSession={onFocusSession}
            onChange={onChange}
            onConfigure={configure}
          />
        </Suspense>
      ) : (
        <ClassicClock locale={locale} now={now} settings={settings} onConfigure={onChange ? configure : undefined} />
      )}
      {(editing || editorPresent) && onChange && (
        <Suspense fallback={null}>
          <HomeTimeEditor
            settings={settings}
            open={editing}
            onChange={onChange}
            onClose={() => setEditing(false)}
            onPresenceChange={(present) => {
              setEditorPresent(present);
              onEditorPresenceChange?.(present);
            }}
          />
        </Suspense>
      )}
    </>
  );
}

function ClassicClock({ locale, now, settings, onConfigure }: {
  locale: LocaleId;
  now: Date;
  settings: AppSettings;
  onConfigure?(): void;
}): React.JSX.Element {
  const ru = locale === "ru";
  const formatLocale = ru ? "ru-RU" : "en-GB";
  const time = now.toLocaleTimeString(formatLocale, { hour: "2-digit", minute: "2-digit" });
  const date = now.toLocaleDateString(formatLocale, { weekday: "short", day: "numeric", month: "long", year: "numeric" });

  return (
    <ClockTile settings={settings} centered>
      {onConfigure && (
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
        </div>
      )}
      <div className="clock-tile__primary">
        <time className="clock-tile__time" dateTime={now.toISOString()}>{settings.homeClockFont === "pixel" ? <PixelDigits value={time} /> : time}</time>
        <span className="clock-tile__date">{date}</span>
      </div>
    </ClockTile>
  );
}
