import { useId, useRef, useState } from "react";
import type { AgentAccountProfile, AgentCliAvailability, AgentProviderId, AppSettings, LimitProviderId } from "../../../../shared/contracts";
import { AGENT_ACCOUNT_HOME_VARIABLES, normalizeAgentAccountProfiles, validHomePath } from "../../../../shared/agentAccountProfiles";
import { LIMIT_PROVIDERS, PROVIDERS, resolveHomeLauncherProviders, resolveHomeLimitProviders, setHomeLauncherProviderEnabled, setHomeLimitProviderEnabled } from "../../lib/providers";
import { setCanvasLauncherItemEnabled } from "../launcher/canvasLauncher";
import { ProviderIcon } from "../../components/ProviderIcon";
import { t } from "../../lib/i18n";

interface Props {
  settings: AppSettings;
  availability: AgentCliAvailability | null;
  onChange(patch: Partial<AppSettings>): Promise<void>;
}

const ACCOUNT_PROVIDERS = Object.keys(AGENT_ACCOUNT_HOME_VARIABLES) as AgentProviderId[];
const hasLimits = (provider: AgentProviderId): boolean => (LIMIT_PROVIDERS as readonly string[]).includes(provider);

export function AgentAccountProfilesSettings({ settings, availability, onChange }: Props): React.JSX.Element {
  const locale = settings.locale;
  const profiles = settings.agentAccountProfiles ?? [];
  const fieldId = useId();
  const [draft, setDraft] = useState<AgentAccountProfile | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const writing = useRef(false);
  const update = (patch: Partial<AgentAccountProfile>): void => {
    setDraft(current => current ? { ...current, ...patch } : current);
    setError(null);
  };
  const write = async (next: AgentAccountProfile[], afterSave: () => void, activate?: AgentAccountProfile): Promise<void> => {
    if (writing.current) return;
    writing.current = true;
    setBusy(true);
    setError(null);
    try {
      let homeLauncherProviders = resolveHomeLauncherProviders(settings);
      let homeLimitProviders = resolveHomeLimitProviders(settings);
      let canvasLauncherItems = settings.canvasLauncherItems;
      const previous = activate && profiles.find(profile => profile.id === activate.id);
      const changedProvider = activate && previous?.provider !== activate.provider;
      if (activate?.launcherEnabled && (changedProvider || !previous?.launcherEnabled)) {
        homeLauncherProviders = setHomeLauncherProviderEnabled(homeLauncherProviders, activate.provider, true);
        canvasLauncherItems = setCanvasLauncherItemEnabled(canvasLauncherItems, activate.provider, true);
      }
      if (activate?.limitsEnabled && hasLimits(activate.provider) && (changedProvider || !previous?.limitsEnabled)) homeLimitProviders = setHomeLimitProviderEnabled(homeLimitProviders, activate.provider as LimitProviderId, true);
      await onChange({ agentAccountProfiles: next, homeLauncherProviders, homeLimitProviders, canvasLauncherItems });
      afterSave();
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : t(locale, "settingsFailed"));
    } finally {
      writing.current = false;
      setBusy(false);
    }
  };
  const save = (): void => {
    if (!draft) return;
    if (!draft.name.trim() || !validHomePath(draft.homePath.trim()) || (draft.binaryPath?.trim() && !validHomePath(draft.binaryPath.trim()))) {
      setError(t(locale, "accountProfileInvalid"));
      return;
    }
    const normalized = normalizeAgentAccountProfiles([{ ...draft, limitsEnabled: hasLimits(draft.provider) && draft.limitsEnabled }])[0];
    if (!normalized) { setError(t(locale, "accountProfileInvalid")); return; }
    const exists = profiles.some(profile => profile.id === draft.id);
    void write(exists ? profiles.map(profile => profile.id === draft.id ? normalized : profile) : [...profiles, normalized], () => setDraft(null), normalized);
  };
  const add = (): void => {
    setError(null);
    setDraft({ id: crypto.randomUUID(), name: "", provider: "codex", homePath: "", launcherEnabled: true, limitsEnabled: true });
  };

  return (
    <div className="account-profiles">
      <p className="account-profiles__help">{t(locale, "accountProfilesHelp")}</p>
      {profiles.length === 0 && !draft && <p className="account-profiles__empty">{t(locale, "accountProfilesEmpty")}</p>}
      {profiles.map(profile => (
        <article className="account-profiles__card" key={profile.id}>
          <div className="account-profiles__identity">
            <ProviderIcon provider={profile.provider} size="small" />
            <div>
              <strong>{profile.name}</strong>
              <small>{PROVIDERS[profile.provider].label} · {profile.binaryPath ? t(locale, "accountProfileCustomCli") : availability?.[profile.provider] ? t(locale, "accountProfileCliFound") : t(locale, "agentCliNotFound")}</small>
            </div>
          </div>
          <code className="account-profiles__path" title={profile.homePath}>{profile.homePath}</code>
          <div className="account-profiles__summary">
            <span>{t(locale, "homeLauncherColumn")}: {t(locale, profile.launcherEnabled ? "on" : "off")}</span>
            {hasLimits(profile.provider) && <span>{t(locale, "homeLimitsColumn")}: {t(locale, profile.limitsEnabled ? "on" : "off")}</span>}
          </div>
          <div className="account-profiles__actions">
            <button type="button" className="account-profiles__secondary" disabled={busy || draft !== null} onClick={() => { setError(null); setDraft({ ...profile }); }}>{t(locale, "accountProfileEdit")}</button>
            <button type="button" className="account-profiles__secondary" disabled={busy || draft !== null} aria-label={`${t(locale, "accountProfileRemove")}: ${profile.name}`} onClick={() => void write(profiles.filter(p => p.id !== profile.id), () => undefined)}>{t(locale, "accountProfileRemove")}</button>
          </div>
        </article>
      ))}
      {draft ? (
        <form className="account-profiles__editor" onSubmit={event => { event.preventDefault(); save(); }} aria-label={t(locale, "accountProfileEditor")}>
          <fieldset disabled={busy}>
            <legend>{t(locale, profiles.some(p => p.id === draft.id) ? "accountProfileEdit" : "accountProfileAdd")}</legend>
            <label htmlFor={`${fieldId}-name`}>{t(locale, "accountProfileName")}</label>
            <input id={`${fieldId}-name`} className="setting-input" value={draft.name} maxLength={80} required autoFocus onChange={event => update({ name: event.target.value })} />
            <label htmlFor={`${fieldId}-provider`}>{t(locale, "accountProfileProvider")}</label>
            <select id={`${fieldId}-provider`} className="setting-select" value={draft.provider} onChange={event => {
              const provider = event.target.value as AgentProviderId;
              update({ provider, limitsEnabled: hasLimits(provider) });
            }}>
              {ACCOUNT_PROVIDERS.map(provider => <option key={provider} value={provider}>{PROVIDERS[provider].label}</option>)}
            </select>
            <label htmlFor={`${fieldId}-home`}>{t(locale, "accountProfileHome")} · {AGENT_ACCOUNT_HOME_VARIABLES[draft.provider]}</label>
            <div className="account-profiles__path-field">
              <input id={`${fieldId}-home`} className="setting-input" value={draft.homePath} maxLength={4096} required placeholder={draft.provider === "codex" ? "~/.codex-work" : ""} onChange={event => update({ homePath: event.target.value })} />
              <button type="button" className="account-profiles__secondary" onClick={() => void window.canvasTTY.dialog.pickDirectory(draft.homePath || settings.lastDirectory).then(path => { if (path) update({ homePath: path }); }).catch(() => setError(t(locale, "settingsFailed")))}>{t(locale, "accountProfileBrowse")}</button>
            </div>
            <small>{t(locale, "accountProfileHomeHelp")}</small>
            <label htmlFor={`${fieldId}-binary`}>{t(locale, "accountProfileBinary")}</label>
            <input id={`${fieldId}-binary`} className="setting-input" value={draft.binaryPath ?? ""} maxLength={4096} placeholder={t(locale, "accountProfileBinaryDefault")} onChange={event => update({ binaryPath: event.target.value })} />
            <label className="account-profiles__check"><input type="checkbox" checked={draft.launcherEnabled} onChange={event => update({ launcherEnabled: event.target.checked })} />{t(locale, "accountProfileShowLauncher")}</label>
            {hasLimits(draft.provider)
              ? <label className="account-profiles__check"><input type="checkbox" checked={draft.limitsEnabled} onChange={event => update({ limitsEnabled: event.target.checked })} />{t(locale, "accountProfileShowUsage")}</label>
              : <small>{t(locale, "accountProfileNoUsage")}</small>}
            <div className="account-profiles__actions">
              <button type="submit" className="setting-inline-action">{t(locale, busy ? "accountProfileSaving" : "accountProfileSave")}</button>
              <button type="button" className="account-profiles__secondary" onClick={() => { setDraft(null); setError(null); }}>{t(locale, "cancel")}</button>
            </div>
          </fieldset>
        </form>
      ) : <button type="button" className="setting-inline-action" disabled={busy || profiles.length >= 64} onClick={add}>+ {t(locale, "accountProfileAdd")}</button>}
      {error && <p role="alert" className="account-profiles__error">{error}</p>}
    </div>
  );
}
