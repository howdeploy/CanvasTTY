import { useId, useRef, useState } from "react";
import type { AgentAccountProfile, AgentCliAvailability, AgentProviderId, AppSettings } from "../../../../shared/contracts";
import { AGENT_ACCOUNT_HOME_VARIABLES, normalizeAgentAccountProfiles } from "../../../../shared/agentAccountProfiles";
import { AGENT_PROVIDERS, PROVIDERS } from "../../lib/providers";
import { ProviderIcon } from "../../components/ProviderIcon";
import { t } from "../../lib/i18n";
import { SettingDropdown } from "./SettingsControls";

interface Props {
  settings: AppSettings;
  availability: AgentCliAvailability | null;
  expertMode: boolean;
  cliDrafts: AppSettings["providerCliOverrides"];
  onEditCli(provider: AgentProviderId, value: string): void;
  onCommitCli(provider: AgentProviderId, value: string): void;
  onChange(patch: Partial<AppSettings>): Promise<void>;
}

export function AgentAccountProfilesSettings({ settings, availability, expertMode, cliDrafts, onEditCli, onCommitCli, onChange }: Props): React.JSX.Element {
  const locale = settings.locale;
  const profiles = settings.agentAccountProfiles ?? [];
  const [provider, setProvider] = useState<AgentProviderId>("codex");
  const canAdd = Boolean(AGENT_ACCOUNT_HOME_VARIABLES[provider]);
  const defaultPath = cliDrafts?.[provider] ?? settings.providerCliOverrides?.[provider] ?? "";
  const name = PROVIDERS[provider].label;
  const fieldId = useId();
  const [draft, setDraft] = useState<AgentAccountProfile | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const writing = useRef(false);
  const update = (patch: Partial<AgentAccountProfile>): void => {
    setDraft(current => current ? { ...current, ...patch } : current);
    setError(null);
  };
  const write = async (next: AgentAccountProfile[], afterSave: () => void): Promise<void> => {
    if (writing.current) return;
    writing.current = true;
    setBusy(true);
    setError(null);
    try {
      await onChange({ agentAccountProfiles: next });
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
    const homePath = draft.homePath.trim();
    const normalized = normalizeAgentAccountProfiles([{ ...draft, homePath, executableOnly: !homePath }])[0];
    if (!normalized) { setError(t(locale, "accountProfileInvalid")); return; }
    const exists = profiles.some(profile => profile.id === draft.id);
    void write(exists ? profiles.map(profile => profile.id === draft.id ? normalized : profile) : [...profiles, normalized], () => setDraft(null));
  };
  const add = (): void => {
    setError(null);
    setDraft({ id: crypto.randomUUID(), name: "", provider, homePath: "", launcherEnabled: true, limitsEnabled: true });
  };

  return (
    <div className="account-profiles">
      <div className="account-profiles__identity">
        <ProviderIcon provider={provider} size="small" />
        <SettingDropdown<AgentProviderId> locale={locale} value={provider} ariaLabel={t(locale, "accountProfileProvider")}
          disabled={busy || Boolean(draft)} onChange={next => { setProvider(next); setError(null); }}>
          {AGENT_PROVIDERS.filter(id => expertMode || AGENT_ACCOUNT_HOME_VARIABLES[id] || settings.providerCliOverrides?.[id] || id === provider)
            .map(id => <option key={id} value={id}>{PROVIDERS[id].label}</option>)}
        </SettingDropdown>
        <small>{t(locale, availability?.[provider] ? "accountProfileCliFound" : "agentCliNotFound")}</small>
      </div>
      <section className="account-profiles__card">
        <label htmlFor={`${fieldId}-default`}><strong>{t(locale, "accountProfileDefault")}</strong></label>
        <div className="account-profiles__path-field">
          <input id={`${fieldId}-default`} className="setting-input" type="text" value={defaultPath} disabled={busy || Boolean(draft)}
            placeholder={t(locale, "agentCliOverridePlaceholder")} aria-label={`${name} · ${t(locale, "accountProfileBinary")}`}
            onChange={event => onEditCli(provider, event.target.value)}
            onBlur={event => onCommitCli(provider, event.target.value)}
            onKeyDown={event => { if (event.key === "Enter") event.currentTarget.blur(); }} />
          {(settings.providerCliOverrides?.[provider] || defaultPath.trim()) && (
            <button type="button" className="account-profiles__secondary" disabled={busy || Boolean(draft)}
              onClick={() => onCommitCli(provider, "")}>{t(locale, "agentCliOverrideClear")}</button>
          )}
        </div>
      </section>
      {profiles.filter(profile => profile.provider === provider && profile.id !== draft?.id).map(profile => (
        <article className="account-profiles__card" key={profile.id}>
          <div className="account-profiles__identity">
            <strong>{profile.name}</strong>
          </div>
          <code className="account-profiles__path">{profile.binaryPath || settings.providerCliOverrides?.[provider] || t(locale, "accountProfileBinaryDefault")}</code>
          {profile.homePath && <code className="account-profiles__path">{AGENT_ACCOUNT_HOME_VARIABLES[provider]}={profile.homePath}</code>}
          <div className="account-profiles__summary">
            <span>{t(locale, "homeLauncherColumn")}: {t(locale, profile.launcherEnabled ? "on" : "off")}</span>
            {profile.homePath && <span>{t(locale, "homeLimitsColumn")}: {t(locale, profile.limitsEnabled ? "on" : "off")}</span>}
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
            <legend>{name} · {t(locale, profiles.some(p => p.id === draft.id) ? "accountProfileEdit" : "accountProfileAdd")}</legend>
            <label htmlFor={`${fieldId}-name`}>{t(locale, "accountProfileName")}</label>
            <input id={`${fieldId}-name`} className="setting-input" value={draft.name} maxLength={80} required autoFocus onChange={event => update({ name: event.target.value })} />
            <label htmlFor={`${fieldId}-binary`}>{t(locale, "accountProfileBinary")}</label>
            <input id={`${fieldId}-binary`} className="setting-input" value={draft.binaryPath ?? ""} maxLength={4096} placeholder={defaultPath || t(locale, "accountProfileBinaryDefault")} onChange={event => update({ binaryPath: event.target.value })} />
            <label htmlFor={`${fieldId}-home`}>{t(locale, "accountProfileHome")} · {AGENT_ACCOUNT_HOME_VARIABLES[draft.provider]}</label>
            <div className="account-profiles__path-field">
              <input id={`${fieldId}-home`} className="setting-input" value={draft.homePath} maxLength={4096} placeholder={draft.provider === "codex" ? "~/.codex-work" : "~/.claude-work"} onChange={event => update({ homePath: event.target.value })} />
              <button type="button" className="account-profiles__secondary" onClick={() => void window.canvasTTY.dialog.pickDirectory(draft.homePath || settings.lastDirectory).then(path => { if (path) update({ homePath: path }); }).catch(() => setError(t(locale, "settingsFailed")))}>{t(locale, "accountProfileBrowse")}</button>
            </div>
            <small>{t(locale, "accountProfileHomeHelp")}</small>
            <label className="account-profiles__check"><input type="checkbox" checked={draft.launcherEnabled} onChange={event => update({ launcherEnabled: event.target.checked })} />{t(locale, "accountProfileShowLauncher")}</label>
            <label className="account-profiles__check"><input type="checkbox" disabled={!draft.homePath.trim()} checked={Boolean(draft.homePath.trim()) && draft.limitsEnabled} onChange={event => update({ limitsEnabled: event.target.checked })} />{t(locale, "accountProfileShowUsage")}</label>
            <div className="account-profiles__actions">
              <button type="submit" className="setting-inline-action">{t(locale, busy ? "accountProfileSaving" : "accountProfileSave")}</button>
              <button type="button" className="account-profiles__secondary" onClick={() => { setDraft(null); setError(null); }}>{t(locale, "cancel")}</button>
            </div>
          </fieldset>
        </form>
      ) : canAdd && <button type="button" className="setting-inline-action" disabled={busy || profiles.length >= 64} onClick={add}>+ {t(locale, "accountProfileAdd")}</button>}
      {error && <p role="alert" className="account-profiles__error">{error}</p>}
    </div>
  );
}
