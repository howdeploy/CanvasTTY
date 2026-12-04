import { useEffect, useRef, useState } from "react";
import type { LocaleId } from "../../../../shared/contracts";
import type { CanvasLinkCommand, CanvasLinkState } from "../../../../shared/canvasLink";
import { CANVASLINK_ANDROID_RELEASE, canvasLinkInstallPrompt } from "../../../../shared/canvasLinkInstall";
import { Segmented, SettingGroup } from "./SettingsControls";
import "./CanvasLinkSettings.css";

export function CanvasLinkSettings({ locale, open }: { locale: LocaleId; open: boolean }): React.JSX.Element {
  const [state, setState] = useState<CanvasLinkState | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [promptCopied, setPromptCopied] = useState(false);
  const revision = useRef(0);
  const text = (ru: string, en: string) => locale === "ru" ? ru : en;

  function copyInstallPrompt() {
    try {
      window.canvasTTY.clipboard.writeText(canvasLinkInstallPrompt(locale));
      setPromptCopied(true);
    } catch {
      setPromptCopied(false);
      setError(text("Не удалось скопировать промпт. Откройте инструкцию.", "Could not copy the prompt. Open the installation guide."));
    }
  }

  useEffect(() => {
    if (!open) return;
    let active = true;
    let timer: ReturnType<typeof setTimeout>;
    async function poll() {
      const current = revision.current;
      try {
        const next = await window.canvasTTY.canvasLink.state();
        if (active && current === revision.current) setState(next);
      } catch {
        if (active) setError(locale === "ru" ? "Не удалось получить состояние подключения." : "Could not read connection status.");
      } finally {
        if (active) timer = setTimeout(poll, 1000);
      }
    }
    void poll();
    return () => { active = false; clearTimeout(timer); };
  }, [open, locale]);

  async function run(action: CanvasLinkCommand) {
    revision.current++;
    setBusy(true);
    setError("");
    try { setState(await window.canvasTTY.canvasLink.command(action)); }
    catch { setError(text("Действие не выполнено. Попробуйте ещё раз.", "The action failed. Try again.")); }
    finally { revision.current++; setBusy(false); }
  }

  const enabled = !!state?.enabled;
  const devices = state?.devices ?? [];
  const seconds = Math.max(0, Math.ceil(((state?.expires ?? 0) - Date.now()) / 1000));
  const status = !state
    ? text("Проверяем состояние…", "Checking status…")
    : !enabled ? text("Выключено", "Off")
    : devices.length
      ? state.phase === "streaming" ? text("Подключено · видео и управление", "Connected · video and control")
        : text("Устройство связано · подключение", "Device paired · connecting")
      : text("Ожидает подключения", "Waiting for connection");

  return (
    <div className="canvaslink-settings" data-canvaslink-settings>
      <SettingGroup
        label={text("Доступ с Android", "Android access")}
        description={`${status}. ${text("Работайте в этом окне с телефона или планшета в одной локальной сети.", "Use this window from your phone or tablet on the same local network.")}`}
      >
        <Segmented
          value={enabled ? "on" : "off"}
          disabled={busy || !state}
          options={[["on", text("Вкл", "On")], ["off", text("Выкл", "Off")]]}
          onChange={(value) => {
            if ((value === "on") !== enabled) void run(value === "on" ? "enable" : "disable");
          }}
        />
      </SettingGroup>

      {enabled && (
        <SettingGroup
          label={text("Подключение устройства", "Pair device")}
          description={text("Откройте CanvasLink на Android, выберите этот компьютер и введите одноразовый код. IP-адрес вводить не нужно.", "Open CanvasLink on Android, select this computer and enter the one-time code. No IP address is needed.")}
          layout="stacked"
        >
          <div className="canvaslink-settings__connection">
            {state?.pin && seconds > 0 ? (
              <div className="canvaslink-settings__code-block">
                <span>{text("Одноразовый код", "One-time code")}</span>
                <output className="canvaslink-settings__code" aria-label={text("Код подключения", "Pairing code")}>{state.pin.slice(0, 3)} {state.pin.slice(3)}</output>
                <small>{text(`Действует ещё ${seconds} с`, `Valid for ${seconds} s`)}</small>
              </div>
            ) : (
              <p className="setting-group__description">
                {devices.length
                  ? text("Устройство связано. Код больше не нужен до завершения сессии.", "Device paired. No code is needed until this session ends.")
                  : text("Срок действия кода истёк. Получите новый код.", "The code expired. Get a new code.")}
              </p>
            )}
            <div className="settings-inline-controls">
              {!devices.length && (
                <button type="button" className="setting-inline-action" disabled={busy} data-canvaslink-action="new-code" onClick={() => void run("new-code")}>
                  {text("Новый код", "New code")}
                </button>
              )}
              {devices.length > 0 && (
                <>
                  <span className="canvaslink-settings__device-badge">
                    {devices.map((device) => device.name || "Android").join(", ")}
                  </span>
                  <button type="button" className="setting-inline-action" disabled={busy} data-canvaslink-action="revoke" onClick={() => void run("revoke")}>
                    {text("Забыть устройство", "Forget device")}
                  </button>
                </>
              )}
            </div>
          </div>
        </SettingGroup>
      )}

      <SettingGroup
        label={text("Установить на Android", "Install on Android")}
        description={text(`Подключите Android по USB с USB-отладкой и скопируйте промпт агенту — он проверит APK и установит приложение. Android 8+ · ${CANVASLINK_ANDROID_RELEASE.version}.`, `Connect Android over USB with USB debugging enabled and copy the prompt to your agent to verify and install the APK. Android 8+ · ${CANVASLINK_ANDROID_RELEASE.version}.`)}
        layout="stacked"
      >
        <div className="settings-inline-controls">
          <button type="button" className="setting-inline-action" onClick={copyInstallPrompt}>
            {text("Скопировать промпт агенту", "Copy prompt for agent")}
          </button>
          <button type="button" className="setting-inline-action" onClick={() => void window.canvasTTY.external.openUrl(locale === "ru" ? CANVASLINK_ANDROID_RELEASE.guideRuUrl : CANVASLINK_ANDROID_RELEASE.guideUrl)}>
            {text("Инструкция и APK", "Guide and APK")}
          </button>
        </div>
        {promptCopied && <p className="setting-group__description" role="status">{text("Промпт скопирован. Вставьте его в чат с агентом на этом компьютере.", "Prompt copied. Paste it into your agent chat on this computer.")}</p>}
      </SettingGroup>

      <SettingGroup
        label={text("Управление с планшета", "Tablet controls")}
        description={text("Коснитесь терминала, чтобы открыть клавиатуру. Ввод передаётся напрямую; Enter запускает команду. При потере связи ввод автоматически не повторяется.", "Tap a terminal to open the keyboard. Input is sent directly; Enter runs the command. Input is never automatically replayed after a disconnect.")}
        layout="stacked"
      >
        <p className="setting-group__description">
          {text("Очки Even G2 и веб-компаньон настраиваются на отдельных вкладках выше. Коды и доступы независимы.", "Even G2 glasses and Web companion are configured in the separate tabs above. Their codes and access are independent.")}
        </p>
      </SettingGroup>

      {error && <p className="settings-error" role="alert">{error}</p>}
    </div>
  );
}
