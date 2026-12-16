import { useRef, useState } from "react";
import { CANVAS_LAUNCHER_ITEMS, type AppSettings, type ProviderId } from "../../../../shared/contracts";
import { normalizeContainerTarget, type ContainerConnection, type ContainerInventory, type ContainerTarget } from "../../../../shared/containerTargets";
import { supportsLaunchModel } from "../../../../shared/launchModel";
import { PROVIDERS, setHomeLauncherProviderEnabled } from "../../lib/providers";
import { t } from "../../lib/i18n";
import { UiIcon } from "../../components/UiIcon";
import { setCanvasLauncherItemEnabled } from "../launcher/canvasLauncher";
import { SettingSelect, SlToggleSwitch } from "./SettingsControls";

function suggestedId({ name, provider }: ContainerTarget): string {
  const prefix = name.toLowerCase().replace(/[^a-z0-9]+/g, "-").slice(0, 31 - provider.length).replace(/-$/, "");
  return prefix ? `${prefix}-${provider}` : "";
}

export function ContainerTargetSettings({ settings, onChange, onLaunch, onContinue }: {
  settings: AppSettings;
  onChange(patch: Partial<AppSettings>): Promise<void>;
  onLaunch?(target: ContainerTarget): Promise<void>;
  onContinue?(target: ContainerTarget): void;
}): React.JSX.Element {
  const { locale, containerTargets: targets } = settings;
  const ru = locale === "ru";
  const [draft, setDraft] = useState<ContainerTarget | null>(null);
  const [editing, setEditing] = useState(false);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const [inventory, setInventory] = useState<ContainerInventory | null>(null);
  const [loading, setLoading] = useState(false);
  const request = useRef(0);
  const discover = async (value: ContainerConnection | null) => {
    const seq = ++request.current;
    setInventory(null);
    setLoading(!!value);
    if (!value) return;
    const { engine, gateway, workspace, runtimeDir } = value;
    try {
      const result = await window.canvasTTY.agents.containerInventory({
        engine, gateway: gateway || undefined, workspace: workspace || undefined, runtimeDir: runtimeDir || undefined
      });
      if (request.current !== seq) return;
      setInventory(result);
      setDraft(current => current && { ...current, gateway: current.gateway || result.gateway, workspace: current.workspace || result.workspace });
    } catch {
      if (request.current === seq) setInventory({ gateways: [], workspaces: [], containers: [], problem: "unavailable" });
    } finally { if (request.current === seq) setLoading(false); }
  };
  const edit = (value: ContainerTarget | null, existing = false, lookup = true) => {
    setDraft(value);
    setEditing(existing);
    setError("");
    void discover(lookup ? value : null);
  };
  const create = () => {
    const { engine = "openshell", gateway, workspace, runtimeDir } = targets.at(-1) ?? {};
    edit({ engine, gateway, workspace, runtimeDir, id: "", name: "", provider: "terminal",
      cwd: settings.lastDirectory, workdir: engine === "openshell" ? "/sandbox" : "/" });
  };
  const paste = async () => {
    try {
      const target = normalizeContainerTarget(JSON.parse(await window.canvasTTY.clipboard.readText()));
      if (!target) throw new Error();
      // Granting control or running a local startup program must be an explicit choice in this editor.
      edit({ ...target, allowAgents: false, startup: undefined }, false, false);
    } catch { setError(ru ? "В буфере нет профиля OpenShell или Podman в формате JSON." : "Copy an OpenShell or Podman profile as JSON first."); }
  };
  const launch = async (target: ContainerTarget) => {
    if (!onLaunch || busy) return;
    setBusy(true);
    setError("");
    try { await onLaunch(target); }
    catch (reason) { setError(reason instanceof Error ? reason.message : t(locale, "launchFailed")); }
    finally { setBusy(false); }
  };
  const save = async (action: "save" | "remove" | "launch") => {
    if (!draft || busy) return;
    const remove = action === "remove";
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
    try {
      await onChange(patch);
      edit(null);
      if (action === "launch" && target) await launch(target);
    }
    catch { setError(t(locale, "settingsFailed")); }
    finally { setBusy(false); }
  };
  const update = (patch: Partial<ContainerTarget>, lookup = false) => {
    if (!draft) return;
    const next = { ...draft, ...patch };
    if ("engine" in patch || "runtimeDir" in patch) next.gateway = undefined;
    if ("engine" in patch || "runtimeDir" in patch || "gateway" in patch) {
      next.workspace = undefined;
      next.startup = undefined;
    }
    const connectionChanged = "engine" in patch || "runtimeDir" in patch || "gateway" in patch || "workspace" in patch;
    if (connectionChanged) next.name = "";
    if (!editing && !("id" in patch) && (!draft.id || draft.id === suggestedId(draft))) next.id = suggestedId(next);
    if (!("allowAgents" in patch) && !("id" in patch)) next.allowAgents = false;
    setDraft(next);
    setError("");
    if (connectionChanged) void discover(lookup ? next : null);
  };
  const pick = async (key: "runtimeDir" | "cwd") => {
    if (!draft) return;
    try {
      const path = await window.canvasTTY.dialog.pickDirectory(draft[key] || settings.lastDirectory);
      if (path && path !== draft[key]) update({ [key]: path }, true);
    } catch { setError(t(locale, "settingsFailed")); }
  };
  const field = (key: keyof ContainerTarget, label: string, placeholder = "") => {
    const directory = key === "cwd" || key === "runtimeDir";
    return <div className="container-target__field">
      <label>{label}
        <input type="text" spellCheck={false} value={String(draft?.[key] ?? "")} placeholder={placeholder}
          disabled={editing && key === "id"} onChange={event => update({ [key]: event.currentTarget.value })} />
      </label>
      {directory && <button type="button" className="api-profile-presets__button" aria-label={label} onClick={() => void pick(key)}>
        <UiIcon name="folder-open" size={16} />
      </button>}
    </div>;
  };
  const choice = (key: "name" | "gateway" | "workspace", label: string, items?: string[]) => {
    if (!items?.length) return field(key, label);
    const current = draft?.[key] || "";
    return <label>{label}
      <SettingSelect ariaLabel={label} value={current} onChange={value => update({ [key]: value }, true)}>
        <option value="" disabled>{ru ? "Выбрать…" : "Select…"}</option>
        {current && !items.includes(current) && <option value={current}>{current}</option>}
        {items.map((name, index) => {
          const state = key === "name" && inventory?.containers[index].state;
          return <option key={name} value={name}>{state ? `${name} · ${state}` : name}</option>;
        })}
      </SettingSelect>
    </label>;
  };
  const allowLabel = ru ? "Разрешить агентам запускать этот профиль" : "Allow agents to launch this target";
  const status = loading ? (ru ? "Ищу контейнеры…" : "Looking for containers…")
    : inventory?.problem === "missing-client" ? (ru ? `Не найден клиент ${draft?.engine}.` : `Missing ${draft?.engine} client.`)
    : inventory?.problem ? (ru ? "Список недоступен. Проверьте подключение или введите имена вручную." : "Check the connection or enter the names manually.")
    : inventory && draft?.engine === "openshell" && !inventory.gateway ? (ru ? "Выберите или укажите шлюз." : "Choose or enter a gateway.")
    : inventory && draft?.engine === "openshell" && !inventory.workspace ? (ru ? "Выберите или укажите рабочее пространство." : "Choose or enter a workspace.")
    : inventory?.containers.length === 0 ? (ru ? "Контейнеров не найдено." : "No containers found.") : "";
  return <div className="agent-launcher-settings" aria-busy={busy}>
    {!draft && <div className="api-profile-presets">
      {targets.map(target => (
        <div key={target.id} className="container-target__preset">
          <button className="api-profile-presets__button" type="button" disabled={busy}
            onClick={() => onLaunch ? void launch(target) : edit(target, true)} title={target.workdir}>
            {onLaunch && (ru ? "Запустить · " : "Launch · ")}{target.id}
            <small>{target.engine} · {target.name} · {PROVIDERS[target.provider].label}</small>
          </button>
          {onContinue && target.provider !== "terminal" && target.provider !== "devin" &&
            <button type="button" className="api-profile-presets__button" disabled={busy}
              aria-label={`${t(locale, "continueSession")} · ${target.id}`} onClick={() => onContinue(target)}>
              {t(locale, "continueSession")}
            </button>}
          {onLaunch && <button className="api-profile-presets__button" type="button" disabled={busy}
            aria-label={`${ru ? "Изменить" : "Edit"} ${target.id}`} onClick={() => edit(target, true)}>
            <UiIcon name="pencil" size={16} />
          </button>}
        </div>
      ))}
      <button className="api-profile-presets__button" type="button" disabled={busy} onClick={create}>{ru ? "+ Профиль" : "+ Profile"}</button>
      <button className="api-profile-presets__button" type="button" disabled={busy} onClick={() => void paste()}>
        {ru ? "Вставить JSON" : "Paste JSON"}
      </button>
    </div>}
    {draft && <fieldset className="agent-launcher-settings__row api-profile-row container-target" disabled={busy}>
      <div className="api-profile-row__fields">
        <label>{ru ? "Среда" : "Environment"}
          <SettingSelect ariaLabel={ru ? "Среда" : "Environment"} value={draft.engine} onChange={engine => update({
            engine: engine as ContainerTarget["engine"], workdir: engine === "openshell" ? "/sandbox" : "/", agentHome: undefined
          }, true)}>
            <option value="openshell">OpenShell</option><option value="podman">Podman</option>
          </SettingSelect>
        </label>
        {field("runtimeDir", ru ? "Отдельный каталог runtime, если есть" : "Dedicated runtime folder, if used", "/…/runtime")}
        {draft.engine === "openshell" && <>
          {choice("gateway", "Gateway", inventory?.gateways)}
          {choice("workspace", "Workspace", inventory?.workspaces)}
        </>}
        <div className="provider-secret__controls api-profile-row__base-url">
          <button type="button" disabled={loading} onClick={() => void discover(draft)}>{ru ? "Обновить список" : "Refresh list"}</button>
          {(loading || inventory) && <button type="button" onClick={() => void discover(null)}>{ru ? "Ввести вручную" : "Enter manually"}</button>}
          <small role="status">{status}</small>
        </div>
        {choice("name", draft.engine === "openshell" ? "Sandbox" : (ru ? "Контейнер" : "Container"), inventory?.containers.map(row => row.name))}
        <label>{ru ? "Агент" : "Agent"}
          <SettingSelect ariaLabel={ru ? "Агент" : "Agent"} value={draft.provider} onChange={provider => update({
            provider: provider as ProviderId, model: undefined, piProvider: undefined, allowAgents: false
          })}>
            {CANVAS_LAUNCHER_ITEMS.map(id => <option key={id} value={id}>{PROVIDERS[id].label}</option>)}
          </SettingSelect>
        </label>
        {field("id", ru ? "ID для запуска · a–z, 0–9, дефис, до 32 знаков" : "Launch id · a–z, 0–9, hyphen, up to 32 chars", "my-project")}
        {field("cwd", ru ? "Папка проекта на хосте" : "Host project folder")}
        {field("workdir", ru ? "Папка проекта в контейнере" : "Container project folder")}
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
        {editing && <button type="button" onClick={() => void save("remove")}>{t(locale, "apiProfileRemove")}</button>}
        <button type="button" onClick={() => edit(null)}>{t(locale, "cancel")}</button>
        <button type="button" disabled={loading} onClick={() => void save("save")}>{t(locale, "apiProfileSave")}</button>
        {onLaunch && <button type="button" disabled={loading} onClick={() => void save("launch")}>
          {ru ? "Сохранить и запустить" : "Save and launch"}
        </button>}
      </div>
    </fieldset>}
    {error && <span role="alert">{error}</span>}
  </div>;
}
