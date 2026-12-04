import { useEffect, useState } from "react";
import type { LocaleId, UpdateStatus } from "../../../../shared/contracts";

export function UpdateSettings({ locale }: { locale: LocaleId }): React.JSX.Element {
  const [status, setStatus] = useState<UpdateStatus>({ type: "idle" });
  const [currentVersion, setCurrentVersion] = useState<string>("");
  const ru = locale === "ru";

  useEffect(() => {
    let live = true;
    let eventSeen = false;
    const unsubscribe = window.canvasTTY.update.onStatus(next => {
      eventSeen = true;
      if (live) setStatus(next);
    });
    void window.canvasTTY.update.status().then(next => {
      if (live && !eventSeen) setStatus(next);
    });
    void window.canvasTTY.appVersion().then(version => { if (live) setCurrentVersion(version); });
    return () => { live = false; unsubscribe(); };
  }, []);

  const busy = status.type === "checking" || status.type === "downloading" || status.type === "installing";
  const version = status.type === "available" || status.type === "ready" ? status.version : null;
  const invoke = (action: () => Promise<void>): void => { void action().catch(() => undefined); };

  return (
    <section
      data-setting-label={ru ? "Обновления" : "Updates"}
      tabIndex={-1}
      className="setting-group setting-group--field setting-group--stacked update-settings"
      aria-live="polite"
    >
      <div className="setting-group__copy">
        <h3>{ru ? "Обновления CanvasTTY" : "CanvasTTY updates"}</h3>
        <p className="setting-group__description">{ru ? "Текущая версия" : "Current version"}: {currentVersion || "…"}</p>
      </div>
      <div className="setting-group__control">
        {status.type === "checking" && <p className="setting-group__description">{ru ? "Проверяем обновления…" : "Checking for updates…"}</p>}
        {status.type === "upToDate" && <p className="setting-group__description">{ru ? "Установлена последняя версия." : "You have the latest version."}</p>}
        {status.type === "available" && <>
          <p className="setting-group__description">{ru ? "Доступна версия" : "Available version"}: {version}</p>
          {status.notes && <p className="setting-group__description update-settings__notes">{status.notes}</p>}
        </>}
        {status.type === "downloading" && <>
          <p className="setting-group__description">{ru ? "Скачиваем…" : "Downloading…"}{status.percent !== undefined ? ` ${Math.round(status.percent)}%` : ""}</p>
          <progress className="setting-progress" max={100} value={status.percent} aria-label={ru ? "Прогресс загрузки" : "Download progress"} />
        </>}
        {status.type === "ready" && <p className="setting-group__description">{ru ? `Версия ${version} готова к установке.` : `Version ${version} is ready to install.`}</p>}
        {status.type === "installing" && <p className="setting-group__description">{ru ? "Устанавливаем обновление…" : "Installing update…"}</p>}
        {status.type === "error" && <p className="settings-error" role="alert">{ru ? "Ошибка обновления" : "Update error"}: {status.message}</p>}
        <div className="settings-inline-controls update-settings__actions">
          <button
            className="setting-inline-action"
            type="button"
            disabled={busy || status.type === "ready"}
            onClick={() => invoke(window.canvasTTY.update.check)}
          >
            {ru ? "Проверить обновления" : "Check for updates"}
          </button>
          {status.type === "available" && (status.manualUrl
            ? (
              <button
                className="setting-inline-action"
                type="button"
                onClick={() => invoke(() => window.canvasTTY.external.openUrl(status.manualUrl!))}
              >
                {ru ? "Открыть релиз" : "Open release"}
              </button>
            )
            : (
              <button
                className="setting-inline-action"
                type="button"
                onClick={() => invoke(window.canvasTTY.update.download)}
              >
                {ru ? "Скачать" : "Download"}
              </button>
            ))}
          {status.type === "ready" && (
            <button
              className="setting-inline-action"
              type="button"
              onClick={() => invoke(window.canvasTTY.update.install)}
            >
              {ru ? "Установить и перезапустить" : "Restart to update"}
            </button>
          )}
        </div>
      </div>
    </section>
  );
}
