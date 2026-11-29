import { useEffect, useState } from "react";
import type { LocaleId, UpdateStatus } from "../../../../shared/contracts";
import { t } from "../../lib/i18n";
import { SettingGroup } from "./SettingsControls";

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

  const statusText =
    status.type === "checking" ? (ru ? "Проверяем обновления…" : "Checking for updates…")
    : status.type === "upToDate" ? (ru ? "Установлена последняя версия." : "You have the latest version.")
    : status.type === "available" ? `${ru ? "Доступна версия" : "Available version"}: ${version}`
    : status.type === "downloading" ? `${ru ? "Скачиваем…" : "Downloading…"} ${status.percent !== undefined ? `${Math.round(status.percent)}%` : ""}`
    : status.type === "ready" ? (ru ? `Версия ${version} готова к установке.` : `Version ${version} is ready to install.`)
    : status.type === "installing" ? (ru ? "Устанавливаем обновление…" : "Installing update…")
    : status.type === "error" ? `${ru ? "Ошибка обновления" : "Update error"}: ${status.message}`
    : `${ru ? "Текущая версия" : "Current version"}: ${currentVersion || "…"}`;

  return (
    <SettingGroup
      label={t(locale, "updates")}
      description={statusText}
      layout="stacked"
    >
      <div className="update-settings" aria-live="polite">
        {status.type === "available" && status.notes && (
          <p className="setting-group__description update-settings__notes">{status.notes}</p>
        )}
        {status.type === "downloading" && (
          <span
            className="setting-progress"
            role="progressbar"
            aria-label={ru ? "Прогресс загрузки" : "Download progress"}
            aria-valuemin={0}
            aria-valuemax={100}
            aria-valuenow={Math.round(status.percent ?? 0)}
          >
            <span style={{ width: `${Math.max(0, Math.min(100, status.percent ?? 0))}%` }} />
          </span>
        )}
        {status.type === "error" && (
          <p className="settings-error" role="alert">{status.message}</p>
        )}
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
    </SettingGroup>
  );
}
