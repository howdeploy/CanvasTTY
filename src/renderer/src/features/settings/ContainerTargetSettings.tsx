import { useState } from "react";
import { CANVAS_LAUNCHER_ITEMS, type AppSettings, type ProviderId } from "../../../../shared/contracts";
import { normalizeContainerTarget, type ContainerTarget } from "../../../../shared/containerTargets";
import { supportsLaunchModel } from "../../../../shared/launchModel";
import { PROVIDERS, setHomeLauncherProviderEnabled } from "../../lib/providers";
import { t } from "../../lib/i18n";
import { setCanvasLauncherItemEnabled } from "../launcher/canvasLauncher";
import { SettingSelect, SlToggleSwitch } from "./SettingsControls";

export function ContainerTargetSettings({ settings, onChange }: {
  settings: AppSettings;
  onChange(patch: Partial<AppSettings>): Promise<void>;
}): React.JSX.Element {
  const { locale, containerTargets: targets } = settings;
  const ru = locale === "ru";
  const [draft, setDraft] = useState<ContainerTarget | null>(null);
  const [editing, setEditing] = useState(false);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const edit = (value: ContainerTarget | null, existing = false) => {
    setDraft(value);
    setEditing(existing);
    setError("");
  };
  const paste = async () => {
    try {
      const target = normalizeContainerTarget(JSON.parse(await window.canvasTTY.clipboard.readText()));
      if (!target) throw new Error();
      // Granting control or running a local startup program must be an explicit choice in this editor.
      edit({ ...target, allowAgents: false, startup: undefined });
    } catch { setError(ru ? "В буфере нет профиля OpenShell или Podman в формате JSON." : "Copy an OpenShell or Podman profile as JSON first."); }
  };
  const save = async (remove = false) => {
    if (!draft || busy) return;
    const target = normalizeContainerTarget(draft);
    if (!remove && (!target || (!editing && targets.some(item => item.id === draft.id)))) {
      setError(ru ? "Проверь уникальность ID, имена и абсолютные пути в профиле." : "Check the unique id, names and absolute paths in this profile.");
      return;
    }
    const containerTargets = targets.filter(item => item.id !== draft.id);
    const patch: Partial<AppSettings> = { containerTargets };
    if (!remove && target) {
      containerTargets.push(target);
      if (!editing && target.provider !== "terminal") {
        patch.homeLauncherProviders = setHomeLauncherProviderEnabled(settings.homeLauncherProviders, target.provider, true);
        patch.canvasLauncherItems = setCanvasLauncherItemEnabled(settings.canvasLauncherItems, target.provider, true);
      }
    }
    setBusy(true);
    try { await onChange(patch); edit(null); }
    catch { setError(t(locale, "settingsFailed")); }
    finally { setBusy(false); }
  };
  const update = (patch: Partial<ContainerTarget>) => setDraft(value => value && { ...value, ...patch });
  const field = (key: keyof ContainerTarget, label: string, placeholder = "") => (
    <label>{label}
      <input type="text" spellCheck={false} value={String(draft?.[key] ?? "")} placeholder={placeholder}
        disabled={editing && key === "id"} onChange={event => update({ [key]: event.currentTarget.value })} />
    </label>
  );
  const allowLabel = ru ? "Разрешить агентам запускать этот профиль" : "Allow agents to launch this target";
  return <div className="agent-launcher-settings">
    {!draft && <div className="api-profile-presets">
      {targets.map(target => (
        <button key={target.id} className="api-profile-presets__button" type="button" onClick={() => edit(target, true)} title={target.workdir}>
          {target.id}<small>{target.engine} · {PROVIDERS[target.provider].label}</small>
        </button>
      ))}
      <button className="api-profile-presets__button" type="button" onClick={() => edit({
        engine: "openshell", id: "", name: "", gateway: "", workspace: "default",
        provider: "pi", cwd: settings.lastDirectory, workdir: "/sandbox"
      })}>{ru ? "+ Профиль" : "+ Target"}</button>
      <button className="api-profile-presets__button" type="button" onClick={() => void paste()}>
        {ru ? "Вставить JSON" : "Paste JSON"}
      </button>
    </div>}
    {draft && <fieldset className="agent-launcher-settings__row api-profile-row container-target" disabled={busy}>
      <div className="api-profile-row__fields">
        {field("id", ru ? "ID для запуска · a–z, 0–9, дефис, до 32 знаков" : "Launch id · a–z, 0–9, hyphen, up to 32 chars", "my-project")}
        <label>{ru ? "Среда" : "Environment"}
          <SettingSelect ariaLabel={ru ? "Среда" : "Environment"} value={draft.engine} onChange={engine => update({
            engine: engine as ContainerTarget["engine"], gateway: undefined, startup: undefined,
            workspace: engine === "openshell" ? "default" : undefined
          })}>
            <option value="openshell">OpenShell · Podman</option><option value="podman">Podman</option>
          </SettingSelect>
        </label>
        <label>{ru ? "Агент" : "Agent"}
          <SettingSelect ariaLabel={ru ? "Агент" : "Agent"} value={draft.provider} onChange={provider => update({
            provider: provider as ProviderId, model: undefined, piProvider: undefined, allowAgents: false
          })}>
            {CANVAS_LAUNCHER_ITEMS.map(id => <option key={id} value={id}>{PROVIDERS[id].label}</option>)}
          </SettingSelect>
        </label>
        {field("name", draft.engine === "openshell" ? "Sandbox" : (ru ? "Контейнер" : "Container"))}
        {draft.engine === "openshell" && <>{field("gateway", "Gateway")}{field("workspace", "Workspace")}</>}
        {field("cwd", ru ? "Папка проекта на хосте" : "Host project folder")}
        {field("workdir", ru ? "Папка проекта в контейнере" : "Container project folder")}
        {field("runtimeDir", ru ? "Отдельный каталог runtime, если есть" : "Dedicated runtime folder, if used", "/…/runtime")}
        {field("agentHome", ru ? "HOME в контейнере с .bashrc, если нужен" : "Container HOME with .bashrc, if needed", "/sandbox/agent_home")}
        {draft.provider === "pi" && field("piProvider", "Pi · --provider", "default")}
        {supportsLaunchModel(draft.provider) && field("model", "--model", "default")}
        {draft.engine === "openshell" && field("startup", ru ? "Запуск сервисов, если шлюз недоступен" : "Start services if the gateway is down",
          ru ? "Путь к доверенной программе или пусто" : "Trusted executable path or blank")}
      </div>
      {draft.startup && <small>{ru ? "Программа будет выполняться на хосте при запуске и восстановлении без дополнительного запроса." : "This program can run on the host at launch and restore without another prompt."}</small>}
      {draft.provider !== "terminal" && <div className="settings-inline-controls">
        <SlToggleSwitch ariaLabel={allowLabel} checked={draft.allowAgents === true} onChange={allowAgents => update({ allowAgents })} />
        {allowLabel}
      </div>}
      {editing && <small>{ru ? "Удаление или смена среды остановит восстановление связанных карточек. Данные контейнера сохранятся." : "Removing or changing this target prevents its cards from restoring. Container data is kept."}</small>}
      <div className="provider-secret__controls">
        {editing && <button type="button" onClick={() => void save(true)}>{t(locale, "apiProfileRemove")}</button>}
        <button type="button" onClick={() => edit(null)}>{t(locale, "cancel")}</button>
        <button type="button" onClick={() => void save()}>{t(locale, "apiProfileSave")}</button>
      </div>
    </fieldset>}
    {error && <span role="alert">{error}</span>}
  </div>;
}
