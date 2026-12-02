import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import type {
  AgentProviderId,
  AppSettings,
  LaunchProfileId,
  LaunchRole,
  PluginLaunchValues,
  ProviderId,
  SessionEnvironmentChoice
} from "../../../../shared/contracts";
import { ProviderIcon } from "../../components/ProviderIcon";
import { UiIcon } from "../../components/UiIcon";
import starIcon from "../../assets/icons/lucide/star.svg";
import { t } from "../../lib/i18n";
import { PROVIDERS } from "../../lib/providers";
import { directoryPathFromClipboard } from "../../lib/directoryPathFromClipboard";
import { LaunchOptionsSection } from "./LaunchOptionsSection";
import {
  availableProfiles,
  BYPASS_CHANGES_NOTHING,
  isolationAvailable,
  resolveDefaultLaunchProfile
} from "../../../../shared/autoMode";
import { PROFILE_LABELS, profileNoteKey } from "../../lib/launchProfiles";
import { historyPathIdentity, projectEnvironmentKey, projectFolderName, projectHistoryKey } from "../../../../shared/projectHistory";

/** The mode the launcher starts in for this CLI: the person's default, else the next one the CLI has. */
export function initialProfile(provider: ProviderId, settings: AppSettings, platform: string): LaunchProfileId {
  return resolveDefaultLaunchProfile(provider, settings, isolationAvailable(settings, platform));
}

interface AgentLaunchDialogProps {
  /** "terminal" opens it only while a plugin environment applies to terminals (folder and Where). */
  provider: ProviderId | null;
  settings: AppSettings;
  projectsAvailable: boolean;
  onClose(): void;
  onAcknowledge(provider: AgentProviderId): Promise<void>;
  /** Persists `agentControlEnabled: true`; only ever called from the explicit button. */
  onEnableAgentControl(): Promise<void>;
  onLaunch(
    provider: ProviderId,
    profile: LaunchProfileId,
    cwd: string,
    role: LaunchRole,
    launchOptions?: Record<string, PluginLaunchValues>,
    environment?: SessionEnvironmentChoice
  ): Promise<void>;
}

export function AgentLaunchDialog({
  provider,
  settings,
  projectsAvailable,
  onClose,
  onAcknowledge,
  onEnableAgentControl,
  onLaunch
}: AgentLaunchDialogProps): React.JSX.Element | null {
  const platform = window.canvasTTY?.window?.platform ?? "";
  const [profile, setProfile] = useState<LaunchProfileId>(provider ? initialProfile(provider, settings, platform) : "normal");
  const [role, setRole] = useState<LaunchRole>("agent");
  const [cwd, setCwd] = useState(settings.lastDirectory);
  const [confirmDanger, setConfirmDanger] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [recentOpen, setRecentOpen] = useState(false);
  const dialogRef = useRef<HTMLElement>(null);
  const pendingFocus = useRef<{ path: string; environmentKey: string; favorite: boolean; source: HTMLButtonElement } | null>(null);
  const [launchOptions, setLaunchOptions] = useState<Record<string, PluginLaunchValues>>({});
  const changeLaunchOptions = useCallback((options: Record<string, PluginLaunchValues>) => setLaunchOptions(options), []);
  const [environment, setEnvironment] = useState<SessionEnvironmentChoice | null>(null);
  const [environmentKey, setEnvironmentKey] = useState<{ choice: SessionEnvironmentChoice; key: string } | null>(null);
  const changeEnvironment = useCallback((choice: SessionEnvironmentChoice | null) => setEnvironment(choice), []);
  const locale = settings.locale;
  const starStyle = { "--ui-icon-source": `url("${starIcon}")` } as React.CSSProperties;

  useEffect(() => {
    if (!provider) { pendingFocus.current = null; return; }
    setProfile(initialProfile(provider, settings, platform));
    setRole("agent");
    setCwd(settings.lastDirectory);
    setConfirmDanger(false);
    setRecentOpen(false);
    setError(null);
  }, [provider, settings.lastDirectory]);

  useEffect(() => {
    let active = true;
    setEnvironmentKey(null);
    if (environment) void window.canvasTTY.settings.projectEnvironmentKey(environment).then((key) => {
      if (active) setEnvironmentKey({ choice: environment, key });
    }).catch(() => undefined);
    return () => { active = false; };
  }, [environment]);

  useLayoutEffect(() => {
    const pending = pendingFocus.current;
    if (!pending || !provider || !projectsAvailable) return;
    const isEnvironment = pending.environmentKey !== projectEnvironmentKey(null);
    const path = historyPathIdentity(pending.path, isEnvironment, platform);
    const project = settings.projectHistory.find((entry) => projectEnvironmentKey(entry.environment) === pending.environmentKey
      && historyPathIdentity(entry.path, Boolean(entry.environment), platform) === path);
    if (!project || project.favorite !== pending.favorite) return;
    pendingFocus.current = null;
    if (document.activeElement !== pending.source && document.activeElement !== document.body) return;
    const dialog = dialogRef.current;
    const key = projectHistoryKey(project);
    const star = [...(dialog?.querySelectorAll<HTMLButtonElement>(".launch-projects__star") ?? [])]
      .find((button) => button.dataset.projectKey === key && button.getAttribute("aria-pressed") === String(pending.favorite));
    (star ?? dialog?.querySelector<HTMLButtonElement>(".launch-projects__toggle")
      ?? dialog?.querySelector<HTMLButtonElement>(".folder-field__picker"))?.focus();
  }, [settings.projectHistory, provider, projectsAvailable, recentOpen, platform]);

  useEffect(() => {
    if (!provider) return;
    const onKeyDown = (event: KeyboardEvent): void => {
      if (event.key === "Escape") onClose();
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [provider, onClose]);

  if (!provider) return null;

  const isTerminal = provider === "terminal";
  const profiles = isTerminal ? [] : availableProfiles(provider, isolationAvailable(settings, platform));
  const acknowledged = isTerminal || settings.acknowledgedDangerousProfiles.includes(provider);
  const dangerKey = PROVIDERS[provider].dangerKey ?? "confirmLaunch";
  // An orchestrator without the endpoint would be a plain session with a
  // misleading badge, so the launch waits for the explicit enable button.
  const endpointMissing = role === "orchestrator" && !settings.agentControlEnabled;
  const projects = projectsAvailable ? settings.projectHistory.filter((project) =>
    projectEnvironmentKey(project.environment) === (environment ? (environmentKey?.choice === environment ? environmentKey.key : null) : projectEnvironmentKey(null))) : [];
  const favorites = projects.filter((project) => project.favorite);
  const recent = projects.filter((project) => !project.favorite);
  const selectProject = (path: string): void => { setCwd(path); setError(null); };
  const setFavorite = async (project: AppSettings["projectHistory"][number], favorite: boolean, source: HTMLButtonElement): Promise<void> => {
    pendingFocus.current = document.activeElement === source
      ? { path: project.path, environmentKey: projectEnvironmentKey(project.environment), favorite, source } : null;
    try { await window.canvasTTY.settings.setProjectFavorite(projectHistoryKey(project), favorite); setError(null); }
    catch { pendingFocus.current = null; setError(t(locale, "projectFavoriteFailed")); }
  };

  const enableEndpoint = async (): Promise<void> => {
    setBusy(true);
    setError(null);
    try {
      await onEnableAgentControl();
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : t(locale, "settingsFailed"));
    } finally {
      setBusy(false);
    }
  };

  const chooseDirectory = async (): Promise<void> => {
    const selected = await window.canvasTTY.dialog.pickDirectory(cwd);
    if (selected) {
      setCwd(selected);
      setError(null);
    }
  };

  const pasteDirectory = async (): Promise<void> => {
    try {
      const path = directoryPathFromClipboard(await window.canvasTTY.clipboard.readText());
      if (!path) {
        setError(t(locale, "clipboardPathMissing"));
        return;
      }
      setCwd(path);
      setError(null);
    } catch {
      setError(t(locale, "clipboardReadFailed"));
    }
  };

  const submit = async (): Promise<void> => {
    if (endpointMissing) return;
    if (profile === "yolo" && !acknowledged && !confirmDanger) {
      setConfirmDanger(true);
      return;
    }

    setBusy(true);
    setError(null);
    try {
      if (profile === "yolo" && !acknowledged && !isTerminal) await onAcknowledge(provider);
      await onLaunch(provider, profile, cwd, role, Object.keys(launchOptions).length > 0 ? launchOptions : undefined,
        environment ?? undefined);
      onClose();
    } catch (reason) {
      const message = reason instanceof Error ? reason.message : "";
      setError(message.includes("Project folder does not exist:")
        ? `${t(locale, "projectDirectoryUnavailable")} ${cwd}` : message || t(locale, "launchFailed"));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="dialog-backdrop" role="presentation" onMouseDown={(event) => {
      if (event.target === event.currentTarget) onClose();
    }}>
      <section ref={dialogRef} className="launch-dialog" role="dialog" aria-modal="true" aria-label={isTerminal ? t(locale, "launchTerminal") : `${t(locale, "launchAgent")}: ${PROVIDERS[provider].label}`}>
        <div className="launch-dialog__toolbar">
          <button className="launch-dialog__close" type="button" onClick={onClose} aria-label={t(locale, "close")}><UiIcon name="close" size={18} /></button>
        </div>

        <div className="launch-dialog__top">
          <div className="launch-dialog__provider"><ProviderIcon provider={provider} size="large" /></div>
          <div className="folder-field">
            <button className="folder-field__picker" type="button" onClick={() => void chooseDirectory()}>
              <UiIcon name="folder" size={28} />
              <span className="folder-field__copy">
                <small>{t(locale, "projectFolder")}</small>
                <strong title={cwd}>{cwd}</strong>
              </span>
              <UiIcon name="chevron" size={20} />
            </button>
            <button className="folder-field__paste" type="button" onClick={() => void pasteDirectory()} title={t(locale, "pasteProjectPath")} aria-label={t(locale, "pasteProjectPath")}>
              <UiIcon name="copy" size={20} />
              <span>{t(locale, "pastePath")}</span>
            </button>
          </div>
        </div>

        {favorites.length > 0 && <div className="launch-projects__favorites" role="group" aria-label={t(locale, "favoriteProjects")}>
          {favorites.map((project) => <div className="launch-projects__favorite" key={projectHistoryKey(project)}>
            <button type="button" className="launch-projects__select" title={project.path} aria-label={project.path}
              onClick={() => selectProject(project.path)}>{projectFolderName(project.path, platform)}</button>
            <button type="button" className="launch-projects__star" aria-pressed="true" data-project-key={projectHistoryKey(project)}
              aria-label={`${t(locale, "removeProjectFavorite")}: ${project.path}`} title={t(locale, "removeProjectFavorite")}
              onClick={(event) => void setFavorite(project, false, event.currentTarget)}><span className="ui-icon launch-projects__star-icon" aria-hidden="true" style={starStyle} /></button>
          </div>)}
        </div>}
        {recent.length > 0 && <div className="launch-projects__recent">
          <button type="button" className="launch-projects__toggle" aria-expanded={recentOpen}
            onClick={() => setRecentOpen((open) => !open)}>{t(locale, "recentProjects")} <UiIcon name="chevron" size={16} /></button>
          {recentOpen && <div className="launch-projects__list">
            {recent.map((project) => <div className="launch-projects__row" key={projectHistoryKey(project)}>
              <button type="button" className="launch-projects__select" title={project.path} onClick={() => selectProject(project.path)}>{project.path}</button>
              <button type="button" className="launch-projects__star" aria-pressed="false" data-project-key={projectHistoryKey(project)}
                aria-label={`${t(locale, "addProjectFavorite")}: ${project.path}`} title={t(locale, "addProjectFavorite")}
                onClick={(event) => void setFavorite(project, true, event.currentTarget)}><span className="ui-icon launch-projects__star-icon" aria-hidden="true" style={starStyle} /></button>
            </div>)}
          </div>}
        </div>}

        {!isTerminal && <div className="role-row" role="group" aria-label={t(locale, "launchRole")}>
          <button className={role === "agent" ? "profile-button profile-button--active" : "profile-button"} type="button" aria-pressed={role === "agent"} onClick={() => setRole("agent")}>{t(locale, "roleAgent")}</button>
          <button className={role === "orchestrator" ? "profile-button profile-button--active" : "profile-button"} type="button" aria-pressed={role === "orchestrator"} onClick={() => setRole("orchestrator")}>{t(locale, "roleOrchestrator")}</button>
        </div>}

        <div className="profile-row" style={{ gridTemplateColumns: profiles.length ? `repeat(${profiles.length}, minmax(min-content, 1fr)) 64px` : "1fr" }}>
          {profiles.map((mode) => (
            <button key={mode} className={profile === mode ? "profile-button profile-button--active" : "profile-button"} type="button"
              title={mode === "ask" ? t(locale, "askNote") : undefined}
              aria-pressed={profile === mode} onClick={() => {
                setProfile(mode);
                setConfirmDanger(false);
              }}>{t(locale, PROFILE_LABELS[mode])}</button>
          ))}
          <button className="launch-submit" type="button" disabled={busy || endpointMissing} onClick={() => void submit()}>
            {busy ? <span className="launch-submit__busy" /> : <UiIcon name="arrow" size={38} />}
          </button>
        </div>

        {role === "orchestrator" && (
          <div className={`role-note ${endpointMissing ? "role-note--off" : ""}`}>
            <span>{t(locale, "orchestratorRoleNote")}</span>
            {!settings.claudeCodeMcpEnabled && <strong>{t(locale, "orchestratorClaudeMcpOff")}</strong>}
            {!settings.grokAcpEnabled && <strong>{t(locale, "orchestratorGrokAcpOff")}</strong>}
            {!settings.kimiAcpEnabled && <strong>{t(locale, "orchestratorKimiAcpOff")}</strong>}
            {endpointMissing && (
              <>
                <strong>{t(locale, "orchestratorEndpointOff")}</strong>
                <button className="role-note__enable" type="button" disabled={busy} onClick={() => void enableEndpoint()}>
                  {t(locale, "enableAgentControl")}
                </button>
              </>
            )}
          </div>
        )}

        <LaunchOptionsSection provider={provider} locale={locale} onChange={changeLaunchOptions} onEnvironmentChange={changeEnvironment} />

        {!isTerminal && profile !== "yolo" && profileNoteKey(provider, profile) && (
          <div className="role-note">
            <span>{t(locale, profileNoteKey(provider, profile)!)}</span>
            {profile !== "normal" && <span>{t(locale, isolationAvailable(settings, platform) ? "isolationNoteOn" : "isolationNoteOff")}</span>}
          </div>
        )}
        {profile === "yolo" && (
          <div className={`danger-note ${confirmDanger ? "danger-note--confirm" : ""}`}>
            <strong>{t(locale, BYPASS_CHANGES_NOTHING.has(provider) ? "bypassChangesNothing" : dangerKey)}</strong>
            {!BYPASS_CHANGES_NOTHING.has(provider) && <span>{t(locale, isolationAvailable(settings, platform) ? "bypassInsideIsolation" : "bypassWithoutIsolation")}</span>}
            {provider === "kimi" && <span>{t(locale, "bypassNoteKimi")}</span>}
            {!acknowledged && <span>{confirmDanger ? t(locale, "dangerousFirstUse") : t(locale, "confirmLaunch")}</span>}
          </div>
        )}
        {error && <div className="dialog-error">{error}</div>}
      </section>
    </div>
  );
}
