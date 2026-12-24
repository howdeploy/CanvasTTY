import type { DuoAccountCapabilities } from "../../../../shared/canvasDuo";
import { useCallback, useEffect, useId, useLayoutEffect, useMemo, useRef, useState } from "react";
import type {
  AgentProviderId,
  AppSettings,
  FileEntry,
  HermesProfileSummary,
  LaunchProfileId,
  LaunchRole,
  PluginLaunchValues,
  ProviderId,
  SessionMetadata,
  SessionEnvironmentChoice
} from "../../../../shared/contracts";
import { containerChoice, isContainerEnvironment } from "../../../../shared/containerTargets";
import type { DuoSharedFolder } from "../../../../shared/canvasDuo";
import { AGENT_ACCOUNT_HOME_VARIABLES } from "../../../../shared/agentAccountProfiles";
import { ProviderIcon } from "../../components/ProviderIcon";
import { UiIcon } from "../../components/UiIcon";
import starIcon from "../../assets/icons/lucide/star.svg";
import { t } from "../../lib/i18n";
import { PROVIDERS } from "../../lib/providers";
import { directoryPathFromClipboard } from "../../lib/directoryPathFromClipboard";
import { LaunchOptionsSection } from "./LaunchOptionsSection";
import { AccountProfilePicker } from "./AccountProfilePicker";
import { SettingDropdown } from "../settings/SettingsControls";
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

function normalizePath(value: string): string {
  const unified = value.replace(/\\/gu, "/");
  return unified.length > 1 && !/^[a-z]:\/$/iu.test(unified) ? unified.replace(/\/+$/u, "") : unified;
}

function parentPathOf(value: string): string {
  const trimmed = value.replace(/[\\/]+$/u, "");
  const index = Math.max(trimmed.lastIndexOf("/"), trimmed.lastIndexOf("\\"));
  if (index < 0) return "";
  const parent = trimmed.slice(0, index);
  return /^[a-z]:$/iu.test(parent) ? `${parent}/` : parent || "/";
}

function isInsideHostFolder(rootPath: string, candidate: string): boolean {
  const root = normalizePath(rootPath);
  const target = normalizePath(candidate);
  const ci = /^[a-z]:\//iu.test(root) || /^[a-z]:\//iu.test(target);
  const r = ci ? root.toLowerCase() : root;
  const c = ci ? target.toLowerCase() : target;
  if (c === r) return true;
  return c.startsWith(r.endsWith("/") ? r : `${r}/`);
}

function relativePathWithinRoot(rootPath: string, targetPath: string): string {
  const root = normalizePath(rootPath);
  const target = normalizePath(targetPath);
  if (!isInsideHostFolder(root, target)) return "";
  if (root.toLowerCase() === target.toLowerCase()) return "";
  const prefix = root.endsWith("/") ? root : `${root}/`;
  return target.slice(prefix.length).replace(/^\/+|\/+$/gu, "");
}

function joinHostPath(rootPath: string, relPath: string): string {
  if (!relPath) return rootPath;
  const sep = rootPath.includes("\\") && !rootPath.includes("/") ? "\\" : "/";
  const base = rootPath.replace(/[\\/]+$/u, "");
  return `${base}${sep}${relPath.split("/").join(sep)}`;
}

function filterAndSortDirs(entries: readonly FileEntry[]): FileEntry[] {
  return entries
    .filter(entry => entry.kind === "directory" && !entry.name.startsWith("."))
    .sort((a, b) => a.name.localeCompare(b.name, undefined, { sensitivity: "base" }));
}

interface AgentLaunchDialogProps {
  /** "terminal" opens it in Duo mode (showing host directories) or while a plugin environment applies. */
  provider: ProviderId | null;
  resumeTargetId?: string;
  settings: AppSettings;
  sessions?: readonly SessionMetadata[];
  localAvailable?: boolean;
  projectsAvailable?: boolean;
  duoAccounts?: { workspaceId: string; canManage: boolean; catalog?: DuoAccountCapabilities };
  /** When set (Duo mode), shows and restricts directory selection strictly to the host's session folders. */
  hostFolders?: readonly DuoSharedFolder[];
  /** When set (Host or Demo), lets the host add/remove shared session folders directly from the picker. */
  onUpdateHostFolders?(nextFolders: string[]): Promise<void>;
  /** Hermes profiles read from disk, or null while the read is still in flight. */
  hermesProfiles: HermesProfileSummary[] | null;
  onClose(): void;
  onAcknowledge(provider: AgentProviderId): Promise<void>;
  /** Persists `agentControlEnabled: true`; only ever called from the explicit button. */
  onEnableAgentControl(): Promise<void>;
  onLaunch(
    provider: ProviderId,
    profile: LaunchProfileId,
    cwd: string,
    hermesProfile: string | null,
    role: LaunchRole,
    launchOptions?: Record<string, PluginLaunchValues>,
    environment?: SessionEnvironmentChoice,
    resume?: { threadId: string; cardId?: string; fork?: true },
    accountProfileId?: string,
    accountProfileRevision?: string
  ): Promise<void>;
}

export function AgentLaunchDialog({
  provider,
  resumeTargetId,
  settings,
  sessions = [],
  localAvailable = true,
  projectsAvailable = true,
  duoAccounts,
  hostFolders,
  onUpdateHostFolders,
  hermesProfiles,
  onClose,
  onAcknowledge,
  onEnableAgentControl,
  onLaunch
}: AgentLaunchDialogProps): React.JSX.Element | null {
  const platform = window.canvasTTY?.window?.platform ?? "";
  const isDuoScoped = hostFolders !== undefined;
  const defaultCwd = isDuoScoped ? (hostFolders[0]?.path ?? "") : settings.lastDirectory;
  const [profile, setProfile] = useState<LaunchProfileId>(provider ? initialProfile(provider, settings, platform) : "normal");
  const [role, setRole] = useState<LaunchRole>("agent");
  const [accountProfileId, setAccountProfileId] = useState("");
  const [accountSelection, setAccountSelection] = useState<{ scope: string; revision: string; name: string } | null>(null);
  const [cwd, setCwd] = useState(defaultCwd);
  const [browsePath, setBrowsePath] = useState(defaultCwd);
  const [selectedRootPath, setSelectedRootPath] = useState(hostFolders?.[0]?.path ?? "");
  const [hostPickerOpen, setHostPickerOpen] = useState(true);
  const [subdirs, setSubdirs] = useState<FileEntry[]>([]);
  const [loadingSubdirs, setLoadingSubdirs] = useState(false);
  const [updatingFolders, setUpdatingFolders] = useState(false);
  const [folderQuery, setFolderQuery] = useState("");
  const [hermesProfile, setHermesProfile] = useState(settings.lastHermesProfile);
  const [profilePickerOpen, setProfilePickerOpen] = useState(false);
  const [activeProfileIndex, setActiveProfileIndex] = useState(0);
  const profilePicker = useRef<HTMLDivElement>(null);
  const profileList = useRef<HTMLDivElement>(null);
  const profileListId = useId();
  const [confirmDanger, setConfirmDanger] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [recentOpen, setRecentOpen] = useState(false);
  const dialogRef = useRef<HTMLElement>(null);
  const pendingFocus = useRef<{ path: string; environmentKey: string; favorite: boolean; source: HTMLButtonElement } | null>(null);
  const [launchOptions, setLaunchOptions] = useState<Record<string, PluginLaunchValues>>({});
  const changeLaunchOptions = useCallback((options: Record<string, PluginLaunchValues>) => setLaunchOptions(options), []);
  const [environment, setEnvironment] = useState<SessionEnvironmentChoice | null>(null);
  const targets = !isDuoScoped && projectsAvailable ? (settings.containerTargets ?? []).filter(item => item.provider === provider) : [];
  const [targetId, setTargetId] = useState(resumeTargetId ?? "");
  const [threadId, setThreadId] = useState("");
  const [cardId, setCardId] = useState("");
  const [fork, setFork] = useState(false);
  const target = targets.find(item => item.id === targetId);
  const [environmentKey, setEnvironmentKey] = useState<{ choice: SessionEnvironmentChoice; key: string } | null>(null);
  const changeEnvironment = useCallback((choice: SessionEnvironmentChoice | null) => {
    // The section reports its initial null on mount, including after leaving Duo.
    if (choice === environment) return;
    setEnvironment(choice);
    setAccountProfileId("");
    setAccountSelection(null);
  }, [environment]);
  const locale = settings.locale;
  const starStyle = { "--ui-icon-source": `url("${starIcon}")` } as React.CSSProperties;
  const ru = locale === "ru";

  const activeHostRoot = useMemo(() => {
    if (!isDuoScoped || !hostFolders.length) return null;
    const explicit = selectedRootPath
      ? hostFolders.find(folder => normalizePath(folder.path) === normalizePath(selectedRootPath))
      : undefined;
    if (explicit && (!browsePath || isInsideHostFolder(explicit.path, browsePath))) return explicit;
    const reference = browsePath || cwd;
    if (reference) {
      // Prefer the most specific matching shared root if nested roots exist.
      const matched = [...hostFolders]
        .filter(folder => isInsideHostFolder(folder.path, reference))
        .sort((a, b) => b.path.length - a.path.length)[0];
      if (matched) return matched;
    }
    return hostFolders[0] ?? null;
  }, [isDuoScoped, hostFolders, selectedRootPath, browsePath, cwd]);

  // Reset dialog state ONLY when the dialog opens or switches provider (never on Duo background updates).
  useEffect(() => {
    if (!provider) { pendingFocus.current = null; return; }
    const initialRoot = isDuoScoped ? (hostFolders[0]?.path ?? "") : "";
    const initialPath = isDuoScoped ? initialRoot : settings.lastDirectory;
    setProfile(initialProfile(provider, settings, platform));
    setTargetId(resumeTargetId ?? (!hasLocalRoute && targets.length === 1 ? targets[0].id : ""));
    setFork(false);
    setThreadId("");
    setCardId("");
    setAccountProfileId("");
    setAccountSelection(null);
    setRole("agent");
    setSelectedRootPath(initialRoot);
    setBrowsePath(initialPath);
    setCwd(initialPath);
    setHostPickerOpen(true);
    setFolderQuery("");
    setHermesProfile(settings.lastHermesProfile);
    setProfilePickerOpen(false);
    setConfirmDanger(false);
    setRecentOpen(false);
    setError(null);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [provider, resumeTargetId]);

  useEffect(() => {
    let active = true;
    setEnvironmentKey(null);
    if (environment) void window.canvasTTY.settings.projectEnvironmentKey(environment).then((key) => {
      if (active) setEnvironmentKey({ choice: environment, key });
    }).catch(() => undefined);
    return () => { active = false; };
  }, [environment]);

  const accountScope = duoAccounts ? duoAccounts.workspaceId : isDuoScoped ? "unsupported-duo" : "local";
  const defaultCli = !duoAccounts && provider && provider !== "terminal" ? settings.providerCliOverrides?.[provider] : undefined;
  const accountProfiles = duoAccounts
    ? (duoAccounts.catalog?.profiles ?? []).filter(account => account.provider === provider && account.launcherEnabled)
        .map(account => ({ ...account, description: ru ? "Аккаунт хоста" : "Host account" }))
    : (settings.agentAccountProfiles ?? []).filter(account => account.provider === provider && account.launcherEnabled)
        .map(account => ({ id: account.id, name: account.name, description: account.homePath || account.binaryPath || "",
          available: localAvailable || Boolean(account.binaryPath),
          revision: JSON.stringify([account.provider, account.homePath, account.binaryPath ?? defaultCli]) }));
  const defaultAvailable = localAvailable && !duoAccounts?.catalog?.profiles.some(account =>
    account.provider === provider && account.defaultAvailable === false);
  const hasLocalRoute = defaultAvailable || accountProfiles.some(account => account.available);
  const localAccountAllowed = environment === null && (!isDuoScoped || Boolean(duoAccounts)) && (!duoAccounts || Boolean(duoAccounts.canManage && duoAccounts.catalog));
  const currentAccount = accountProfiles.find(account => account.id === accountProfileId);
  const accountSelectionInvalid = Boolean(accountProfileId && (!localAccountAllowed || !currentAccount?.available
    || accountSelection?.scope !== accountScope || accountSelection?.revision !== currentAccount.revision));
  const selectionAtLaunch = useRef(accountSelection);
  selectionAtLaunch.current = accountSelectionInvalid ? null : accountSelection;
  const accountSelectionError = accountSelectionInvalid
    ? (ru ? "Профиль изменился или недоступен. Выберите профиль заново."
      : "This launch profile changed or is unavailable. Choose a profile again.") : undefined;
  const chooseAccount = (id: string): void => {
    const selected = accountProfiles.find(account => account.id === id);
    setAccountProfileId(id);
    setAccountSelection(selected ? { scope: accountScope, revision: selected.revision, name: selected.name } : null);
    setError(null);
  };

  useLayoutEffect(() => {
    const pending = pendingFocus.current;
    if (!pending || !provider || !projectsAvailable || isDuoScoped) return;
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
  }, [settings.projectHistory, provider, projectsAvailable, isDuoScoped, recentOpen, platform]);

  // If the host changes shared folders while open, only adjust browsePath/cwd if they became invalid.
  useEffect(() => {
    if (!provider || !isDuoScoped) return;
    if (!hostFolders.length) {
      setSelectedRootPath("");
      setBrowsePath("");
      setCwd("");
      return;
    }
    const fallback = hostFolders[0].path;
    if (!browsePath || !hostFolders.some(folder => isInsideHostFolder(folder.path, browsePath))) {
      setSelectedRootPath(fallback);
      setBrowsePath(fallback);
    }
    if (!cwd || !hostFolders.some(folder => isInsideHostFolder(folder.path, cwd))) {
      setCwd(fallback);
    }
  }, [provider, isDuoScoped, hostFolders, browsePath, cwd]);

  // Load visible subdirectories of the currently browsed host directory.
  useEffect(() => {
    if (!provider || !isDuoScoped || !browsePath) {
      setSubdirs([]);
      setLoadingSubdirs(false);
      return;
    }
    let active = true;
    let openedRootId: string | null = null;
    setFolderQuery("");
    setLoadingSubdirs(true);
    void (async () => {
      try {
        const descriptor = await window.canvasTTY.files.registerRoot({ rootType: "folder", folderPath: browsePath });
        if (!active) {
          if (descriptor) void window.canvasTTY.files.closeRoot(descriptor.rootId).catch(() => undefined);
          return;
        }
        if (!descriptor?.available) {
          setSubdirs([]);
          return;
        }
        openedRootId = descriptor.rootId;
        const entries = await window.canvasTTY.files.list(descriptor.rootId, "");
        if (active) setSubdirs(filterAndSortDirs(entries));
      } catch {
        if (active) setSubdirs([]);
      } finally {
        if (active) setLoadingSubdirs(false);
        if (openedRootId) {
          const toClose = openedRootId;
          openedRootId = null;
          void window.canvasTTY.files.closeRoot(toClose).catch(() => undefined);
        }
      }
    })();
    return () => { active = false; };
  }, [provider, isDuoScoped, browsePath]);

  useEffect(() => {
    if (!provider || provider !== "hermes" || !hermesProfiles || hermesProfiles.length === 0) return;
    if (!hermesProfiles.some((candidate) => candidate.name === hermesProfile)) {
      setHermesProfile(hermesProfiles[0]?.name ?? "");
    }
  }, [provider, hermesProfiles, hermesProfile]);

  useEffect(() => {
    if (!profilePickerOpen) return;
    profileList.current?.querySelectorAll<HTMLButtonElement>('[role="option"]')[activeProfileIndex]?.focus();
  }, [profilePickerOpen, activeProfileIndex]);

  useEffect(() => {
    if (!profilePickerOpen) return;
    const onPointerDown = (event: PointerEvent): void => {
      if (!profilePicker.current?.contains(event.target as Node)) {
        setProfilePickerOpen(false);
      }
    };
    document.addEventListener("pointerdown", onPointerDown, true);
    return () => document.removeEventListener("pointerdown", onPointerDown, true);
  }, [profilePickerOpen]);

  useEffect(() => {
    if (!provider) return;
    const onKeyDown = (event: KeyboardEvent): void => {
      if (event.key === "Escape") {
        if (profilePickerOpen) setProfilePickerOpen(false);
        else onClose();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [provider, profilePickerOpen, onClose]);

  const breadcrumbs = useMemo(() => {
    if (!activeHostRoot) return [] as { label: string; path: string }[];
    const items: { label: string; path: string }[] = [{ label: activeHostRoot.label, path: activeHostRoot.path }];
    const rel = relativePathWithinRoot(activeHostRoot.path, browsePath);
    if (!rel) return items;
    const parts = rel.split("/").filter(Boolean);
    let acc = "";
    for (const part of parts) {
      acc = acc ? `${acc}/${part}` : part;
      items.push({ label: part, path: joinHostPath(activeHostRoot.path, acc) });
    }
    return items;
  }, [activeHostRoot, browsePath]);

  const visibleSubdirs = useMemo(() => {
    const query = folderQuery.trim().toLowerCase();
    if (!query) return subdirs;
    return subdirs.filter(entry => entry.name.toLowerCase().includes(query));
  }, [subdirs, folderQuery]);

  if (!provider) return null;

  const isTerminal = provider === "terminal";
  const local = !target && (hasLocalRoute || Boolean(accountProfileId));
  const profiles = isTerminal || !local ? [] : availableProfiles(provider, isolationAvailable(settings, platform));
  const containerMissing = resumeTargetId ? target?.id !== resumeTargetId || !threadId.trim()
    : !target && (Boolean(targetId) || !hasLocalRoute);
  const targetMissing = containerMissing || (!target && (accountSelectionInvalid || (!accountProfileId && !defaultAvailable)));
  const stopped = target ? sessions.filter(session => session.provider === provider && session.exitCode !== null
    && session.role === "agent" && session.profile === "normal" && !session.hermesProfile && !session.accountProfile
    && (!session.environment || (isContainerEnvironment(session.environment) && session.environment.kind === target.id))
    && historyPathIdentity(session.cwd, false, platform) === historyPathIdentity(target.cwd, false, platform)) : [];
  const acknowledged = isTerminal || settings.acknowledgedDangerousProfiles.includes(provider);
  const dangerKey = PROVIDERS[provider].dangerKey ?? "confirmLaunch";
  const profileOptions = hermesProfiles ?? [];
  const selectedProfile = profileOptions.find((candidate) => candidate.name === hermesProfile) ?? profileOptions[0];
  const openProfilePicker = (): void => {
    const index = Math.max(0, profileOptions.findIndex((candidate) => candidate.name === hermesProfile));
    setActiveProfileIndex(index);
    setProfilePickerOpen(true);
    requestAnimationFrame(() => profileList.current?.focus());
  };
  const pickProfile = (name: string): void => {
    setHermesProfile(name);
    setProfilePickerOpen(false);
  };
  const onProfilePickerKeyDown = (event: React.KeyboardEvent): void => {
    if (!profilePickerOpen) {
      if (event.key === "ArrowDown" || event.key === "ArrowUp" || event.key === "Enter" || event.key === " ") {
        event.preventDefault();
        openProfilePicker();
      }
      return;
    }
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      if (profileOptions.length === 0) return;
      const step = event.key === "ArrowDown" ? 1 : -1;
      setActiveProfileIndex((index) => (index + step + profileOptions.length) % profileOptions.length);
    } else if (event.key === "Enter" || event.key === " ") {
      event.preventDefault();
      const chosen = profileOptions[activeProfileIndex];
      if (chosen) pickProfile(chosen.name);
    } else if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      setProfilePickerOpen(false);
    }
  };
  // An orchestrator without the endpoint would be a plain session with a
  // misleading badge, so the launch waits for the explicit enable button.
  const endpointMissing = !target && role === "orchestrator" && !settings.agentControlEnabled;
  const showProjectHistory = projectsAvailable && !isDuoScoped && local;
  const projects = showProjectHistory ? settings.projectHistory.filter((project) =>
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
  const hostFolderMissing = isDuoScoped && (!cwd || !hostFolders.some(folder => isInsideHostFolder(folder.path, cwd)));
  const parentBrowse = isDuoScoped && browsePath ? parentPathOf(browsePath) : "";
  const canStepUp = Boolean(
    isDuoScoped
    && parentBrowse
    && normalizePath(parentBrowse) !== normalizePath(browsePath)
    && hostFolders.some(folder => isInsideHostFolder(folder.path, parentBrowse))
  );

  const openHostDirectory = (targetPath: string, rootPath?: string): void => {
    if (rootPath !== undefined) setSelectedRootPath(rootPath);
    setBrowsePath(targetPath);
    setCwd(targetPath);
  };

  const addHostFolderPath = async (folderPath: string): Promise<void> => {
    if (!onUpdateHostFolders || !hostFolders || updatingFolders) return;
    const existing = hostFolders.map(folder => folder.path);
    const alreadyExists = existing.some(item => normalizePath(item) === normalizePath(folderPath));
    const next = alreadyExists ? existing : [...existing, folderPath];
    setUpdatingFolders(true);
    setError(null);
    try {
      if (!alreadyExists) await onUpdateHostFolders(next);
      openHostDirectory(folderPath, folderPath);
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setUpdatingFolders(false);
    }
  };

  const pickAndAddHostFolder = async (): Promise<void> => {
    if (!onUpdateHostFolders || updatingFolders) return;
    try {
      const picked = await window.canvasTTY.dialog.pickDirectory(cwd || activeHostRoot?.path || settings.lastDirectory);
      if (!picked) return;
      await addHostFolderPath(picked);
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
    }
  };

  const removeHostFolderPath = async (folderPath: string): Promise<void> => {
    if (!onUpdateHostFolders || !hostFolders || updatingFolders) return;
    const next = hostFolders
      .map(folder => folder.path)
      .filter(item => normalizePath(item) !== normalizePath(folderPath));
    setUpdatingFolders(true);
    setError(null);
    try {
      await onUpdateHostFolders(next);
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setUpdatingFolders(false);
    }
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
    if (isDuoScoped) {
      setHostPickerOpen(open => !open);
      return;
    }
    const selected = await window.canvasTTY.dialog.pickDirectory(cwd);
    if (selected) {
      setCwd(selected);
      setError(null);
    }
  };

  const pasteDirectory = async (): Promise<void> => {
    if (isDuoScoped) return;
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
    if (busy || endpointMissing || hostFolderMissing || targetMissing) return;
    if (!target && profile === "yolo" && !acknowledged && !confirmDanger) {
      setConfirmDanger(true);
      return;
    }

    setBusy(true);
    setError(null);
    try {
      if (target) {
        await onLaunch(provider, "normal", target.cwd, null, "agent", undefined, containerChoice(target.id),
          threadId.trim() ? { threadId: threadId.trim(), ...(fork ? { fork: true } : cardId ? { cardId } : {}) } : undefined);
      } else {
        if (profile === "yolo" && !acknowledged && !isTerminal) await onAcknowledge(provider);
        if (accountSelection !== selectionAtLaunch.current) throw new Error(t(locale, "accountProfilePrompt"));
        await onLaunch(provider, profile, cwd, provider === "hermes" ? hermesProfile || null : null, role,
          Object.keys(launchOptions).length > 0 ? launchOptions : undefined,
          environment ?? undefined, undefined, accountProfileId || undefined,
          duoAccounts && accountProfileId ? accountSelection?.revision : undefined);
      }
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
      if (event.target === event.currentTarget && !event.currentTarget.querySelector('[role="listbox"]:popover-open')) onClose();
    }}>
      <section ref={dialogRef} className="launch-dialog" role="dialog" aria-modal="true" aria-label={isTerminal ? t(locale, "launchTerminal") : `${t(locale, "launchAgent")}: ${PROVIDERS[provider].label}`}>
        <div className="launch-dialog__toolbar">
          <button className="launch-dialog__close" type="button" onClick={onClose} aria-label={t(locale, "close")}><UiIcon name="close" size={18} /></button>
        </div>

        <div className="launch-dialog__top">
          <div className="launch-dialog__provider"><ProviderIcon provider={provider} size="large" /></div>
          {target ? (
            <div className="folder-field">
              <span className="folder-field__copy container-mapping">
                <small>{target.name} · {target.cwd}</small>
                <strong title={target.workdir}>{target.workdir}</strong>
              </span>
            </div>
          ) : containerMissing && targets.length > 0 ? (
            <strong>{ru ? "Выбери профиль для запуска" : "Choose a launch target"}</strong>
          ) : isDuoScoped ? (
            <div className="folder-field folder-field--host">
              <button
                className="folder-field__picker"
                type="button"
                aria-expanded={hostPickerOpen}
                onClick={() => setHostPickerOpen(open => !open)}
              >
                <UiIcon name="folder-open" size={28} />
                <span className="folder-field__copy">
                  <small>{ru ? "Директория хоста сессии" : "Session host directory"}</small>
                  <strong title={cwd || undefined}>
                    {cwd || (ru ? "Хост не выбрал общие папки" : "No shared host folders")}
                  </strong>
                </span>
                <span className={`folder-field__chevron ${hostPickerOpen ? "folder-field__chevron--open" : ""}`} aria-hidden="true">
                  <UiIcon name="chevron" size={20} />
                </span>
              </button>
              {canStepUp && (
                <button
                  type="button"
                  className="folder-field__paste folder-field__up-action"
                  title={ru ? "На уровень выше" : "Parent folder"}
                  aria-label={ru ? "На уровень выше" : "Parent folder"}
                  onClick={() => openHostDirectory(parentBrowse)}
                >
                  <span className="folder-field__up-arrow" aria-hidden="true">↑</span>
                  <span>{ru ? "Выше" : "Up"}</span>
                </button>
              )}
            </div>
          ) : (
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
          )}
        </div>

        {targets.length > 0 && <div className="launch-advanced">
          <div className="launch-advanced__where">
            {t(locale, "launchWhere")}
            <SettingDropdown locale={locale} ariaLabel={t(locale, "launchWhere")} value={targetId} disabled={busy || !!resumeTargetId} onChange={value => {
              setTargetId(value);
              chooseAccount("");
              setFork(false);
              setCardId("");
              setThreadId("");
              setError(null);
              setConfirmDanger(false);
            }}>
              {[
                <option key="" value="" disabled={!hasLocalRoute}>{hasLocalRoute ? t(locale, "launchWhereLocal") : ru ? "Выбери профиль" : "Choose a target"}</option>,
                ...targets.map(item => <option key={item.id} value={item.id}>
                  {item.engine === "openshell" ? "OpenShell" : "Podman"} · {item.id} · {item.name}
                </option>)
              ]}
            </SettingDropdown>
          </div>
          {target && !isTerminal && provider !== "devin" && (
            <label className="launch-advanced__where">
              {ru ? "ID диалога" : "Conversation ID"}
              <input type="text" value={threadId} disabled={busy} spellCheck={false} maxLength={128}
                autoFocus={!!resumeTargetId} required={!!resumeTargetId}
                placeholder={resumeTargetId ? (ru ? "Введите ID диалога" : "Enter a conversation ID")
                  : ru ? "Оставь пустым для нового диалога" : "Leave blank for a new conversation"}
                onChange={event => {
                  setThreadId(event.currentTarget.value);
                  if (!event.currentTarget.value.trim()) { setCardId(""); setFork(false); }
                }} />
            </label>
          )}
          {target && threadId.trim() && provider === "pi" && <label className="role-note">
            <span><input type="checkbox" checked={fork} disabled={busy}
              onChange={event => { setFork(event.currentTarget.checked); setCardId(""); }} />{" "}
              {ru ? "Открыть копию диалога" : "Open a copy of the conversation"}</span>
            <span>{ru ? "Выбери копию, если прежний Pi ещё работает. У копии будет свой ID."
              : "Choose a copy if the original Pi is still running. The copy gets its own ID."}</span>
          </label>}
          {target && threadId.trim() && !fork && stopped.length > 0 && <div className="launch-advanced__where">
            {ru ? "Карточка" : "Card"}
            <SettingDropdown locale={locale} ariaLabel={ru ? "Карточка" : "Card"} value={cardId} disabled={busy} onChange={setCardId}>
              {[
                <option key="" value="">{ru ? "Новая карточка" : "New card"}</option>,
                ...stopped.map(card => <option value={card.id} key={card.id}>{ru ? "Восстановить" : "Reconnect"} · {card.title}</option>)
              ]}
            </SettingDropdown>
          </div>}
          {target && <div className="role-note">{ru
            ? "Обычный режим. Используются настройки и CLI внутри контейнера. Закрытие окна не удалит среду."
            : "Normal mode uses the CLI and settings inside the container. Closing the card keeps the environment."}</div>}
        </div>}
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

        {isDuoScoped && hostPickerOpen && (
          <section className="host-folder-picker" aria-label={ru ? "Выбор директории хоста" : "Choose host directory"}>
            {hostFolders.length > 0 && activeHostRoot ? (
              <>
                <aside className="host-folder-picker__sidebar" aria-label={ru ? "Доступные папки хоста" : "Shared host folders"}>
                  <span className="host-folder-picker__label">
                    {ru ? "Корневые папки" : "Shared roots"}
                  </span>
                  <div className="host-folder-picker__roots" role="list">
                    {hostFolders.map(folder => {
                      const isCurrentRoot = normalizePath(folder.path) === normalizePath(activeHostRoot.path);
                      return (
                        <div
                          key={folder.path}
                          role="listitem"
                          className={`host-folder-picker__root-item ${isCurrentRoot ? "host-folder-picker__root-item--active" : ""}`}
                        >
                          <button
                            type="button"
                            className="host-folder-picker__root"
                            title={folder.path}
                            aria-pressed={isCurrentRoot}
                            onClick={() => openHostDirectory(folder.path, folder.path)}
                          >
                            <UiIcon name={isCurrentRoot ? "folder-open" : "folder"} size={14} />
                            <span>{folder.label}</span>
                          </button>
                          {onUpdateHostFolders && (
                            <button
                              type="button"
                              className="host-folder-picker__root-remove"
                              disabled={updatingFolders}
                              title={ru ? "Убрать папку из доступа" : "Remove shared folder"}
                              aria-label={ru ? "Убрать папку из доступа" : "Remove shared folder"}
                              onClick={() => void removeHostFolderPath(folder.path)}
                            >
                              ×
                            </button>
                          )}
                        </div>
                      );
                    })}
                  </div>
                  {onUpdateHostFolders && (
                    <button
                      type="button"
                      className="host-folder-picker__add-btn"
                      disabled={updatingFolders}
                      onClick={() => void pickAndAddHostFolder()}
                    >
                      <UiIcon name="plus" size={13} />
                      <span>{ru ? "Добавить папку" : "Add folder"}</span>
                    </button>
                  )}
                </aside>

                <div className="host-folder-picker__main">
                  <div className="host-folder-picker__bar">
                    <nav className="host-folder-picker__crumbs" aria-label={ru ? "Путь к папке" : "Folder path"}>
                      {breadcrumbs.map((crumb, index) => {
                        const isLast = index === breadcrumbs.length - 1;
                        return (
                          <span key={crumb.path} className="host-folder-picker__crumb-item">
                            {index > 0 && <span className="host-folder-picker__crumb-sep" aria-hidden="true">/</span>}
                            <button
                              type="button"
                              className={`host-folder-picker__crumb ${isLast ? "host-folder-picker__crumb--current" : ""}`}
                              onClick={() => openHostDirectory(crumb.path)}
                              title={crumb.path}
                            >
                              {crumb.label}
                            </button>
                          </span>
                        );
                      })}
                    </nav>
                    <label className="host-folder-picker__search-wrap">
                      <UiIcon name="search" size={13} />
                      <input
                        type="search"
                        className="host-folder-picker__search"
                        value={folderQuery}
                        onChange={event => setFolderQuery(event.target.value)}
                        placeholder={ru ? "Фильтр…" : "Filter…"}
                        aria-label={ru ? "Поиск папки" : "Filter folders"}
                      />
                    </label>
                  </div>

                  <div className="host-folder-picker__tree" role="list" aria-label={ru ? "Подпапки хоста" : "Host subfolders"}>
                    {canStepUp && !folderQuery.trim() && (
                      <button
                        type="button"
                        className="host-folder-picker__row host-folder-picker__row--up"
                        onClick={() => openHostDirectory(parentBrowse)}
                        title={parentBrowse}
                      >
                        <span className="host-folder-picker__up-icon" aria-hidden="true">↑</span>
                        <span className="host-folder-picker__name">..</span>
                        <span className="host-folder-picker__rel">{ru ? "На уровень выше" : "Parent folder"}</span>
                      </button>
                    )}
                    {loadingSubdirs ? (
                      <p className="host-folder-picker__empty">{ru ? "Загрузка папок…" : "Loading folders…"}</p>
                    ) : visibleSubdirs.length > 0 ? (
                      visibleSubdirs.map(entry => {
                        const nextPath = joinHostPath(browsePath, entry.name);
                        const isSelected = normalizePath(cwd) === normalizePath(nextPath);
                        const isAlreadyRoot = hostFolders.some(folder => normalizePath(folder.path) === normalizePath(nextPath));
                        return (
                          <div
                            key={entry.name}
                            role="listitem"
                            className={`host-folder-picker__row ${isSelected ? "host-folder-picker__row--selected" : ""}`}
                          >
                            <button
                              type="button"
                              className="host-folder-picker__row-main"
                              title={ru ? `${nextPath} — клик: выбрать, двойной клик: открыть` : `${nextPath} — click to select, double-click to open`}
                              aria-pressed={isSelected}
                              onClick={() => setCwd(nextPath)}
                              onDoubleClick={() => openHostDirectory(nextPath)}
                            >
                              <UiIcon name={isSelected ? "folder-open" : "folder"} size={14} />
                              <span className="host-folder-picker__name">{entry.name}</span>
                              {isSelected && (
                                <span className="host-folder-picker__check" aria-hidden="true">
                                  <UiIcon name="done" size={13} />
                                </span>
                              )}
                            </button>
                            {onUpdateHostFolders && !isAlreadyRoot && (
                              <button
                                type="button"
                                className="host-folder-picker__row-action"
                                disabled={updatingFolders}
                                title={ru ? "Добавить в доступные корневые папки" : "Add to shared root folders"}
                                aria-label={ru ? "Добавить в доступные корневые папки" : "Add to shared root folders"}
                                onClick={() => void addHostFolderPath(nextPath)}
                              >
                                <UiIcon name="plus" size={12} />
                              </button>
                            )}
                            <button
                              type="button"
                              className="host-folder-picker__row-action"
                              title={ru ? "Открыть папку" : "Open folder"}
                              aria-label={ru ? "Открыть папку" : "Open folder"}
                              onClick={() => openHostDirectory(nextPath)}
                            >
                              <span aria-hidden="true">›</span>
                            </button>
                          </div>
                        );
                      })
                    ) : (
                      <p className="host-folder-picker__empty">
                        {folderQuery.trim()
                          ? (ru ? "Подходящих папок не найдено" : "No matching folders")
                          : (ru ? "Нет подпапок — запуск откроется в выбранной папке" : "No subfolders — launch will use the selected folder")}
                      </p>
                    )}
                  </div>
                </div>
              </>
            ) : (
              <div className="host-folder-picker__empty host-folder-picker__empty--solo">
                <p>
                  {ru ? "Не выбрано ни одной доступной папки для запуска терминалов." : "No shared directories selected for launching terminals."}
                </p>
                {onUpdateHostFolders && (
                  <button
                    type="button"
                    className="host-folder-picker__add-btn host-folder-picker__add-btn--inline"
                    disabled={updatingFolders}
                    onClick={() => void pickAndAddHostFolder()}
                  >
                    <UiIcon name="plus" size={13} />
                    <span>{ru ? "Добавить папку" : "Add folder"}</span>
                  </button>
                )}
              </div>
            )}
          </section>
        )}

        {local && provider === "hermes" && (
          <div className="field-row">
            <span className="field-row__label" id={`${profileListId}-label`}>{t(locale, "hermesProfile")}</span>
            <div className="profile-picker" ref={profilePicker} onKeyDown={onProfilePickerKeyDown}>
              <button
                className="profile-picker__trigger"
                type="button"
                aria-haspopup="listbox"
                aria-expanded={profilePickerOpen}
                aria-controls={profilePickerOpen ? profileListId : undefined}
                aria-labelledby={`${profileListId}-label`}
                aria-label={t(locale, "hermesProfile")}
                disabled={hermesProfiles === null || profileOptions.length === 0}
                onClick={() => {
                  if (profilePickerOpen) setProfilePickerOpen(false);
                  else openProfilePicker();
                }}
              >
                <span className="profile-picker__value">
                  <strong>{selectedProfile?.label ?? hermesProfile}</strong>
                  {selectedProfile?.description && <small>{selectedProfile.description}</small>}
                </span>
                <span className={`profile-picker__chevron ${profilePickerOpen ? "profile-picker__chevron--open" : ""}`}>
                  <UiIcon name="chevron" size={18} />
                </span>
              </button>

              {profilePickerOpen && (
                <div className="profile-picker__list" role="listbox" id={profileListId} ref={profileList} tabIndex={-1}>
                  {hermesProfiles?.map((candidate, index) => (
                    <button
                      key={candidate.name}
                      className={`profile-picker__option ${candidate.name === hermesProfile ? "profile-picker__option--active" : ""}`}
                      type="button"
                      role="option"
                      aria-selected={candidate.name === hermesProfile}
                      title={candidate.description ?? candidate.home}
                      onMouseEnter={() => setActiveProfileIndex(index)}
                      onClick={() => pickProfile(candidate.name)}
                    >
                      <span className="profile-picker__option-copy">
                        <strong>{candidate.label}</strong>
                        {candidate.description && <small>{candidate.description}</small>}
                      </span>
                      {candidate.name === hermesProfile && <UiIcon name="done" size={16} />}
                    </button>
                  ))}
                </div>
              )}
            </div>
            {hermesProfiles === null && <small className="field-row__hint">{t(locale, "hermesProfileLoading")}</small>}
            {hermesProfiles?.length === 0 && <small className="field-row__hint">{t(locale, "hermesProfileUnavailable")}</small>}
          </div>
        )}

        {local && !isTerminal && AGENT_ACCOUNT_HOME_VARIABLES[provider] && (accountProfiles.length > 0 || accountProfileId || (duoAccounts && !duoAccounts.catalog)) && (
          <AccountProfilePicker key={provider} profiles={accountProfiles} value={accountProfileId} defaultAvailable={defaultAvailable} defaultCli={defaultCli}
            selectedName={accountSelectionInvalid ? accountSelection?.name : undefined} disabled={busy || (!localAccountAllowed && !accountProfileId)}
            unavailableReason={accountSelectionError ?? (duoAccounts && !duoAccounts.catalog ? (ru ? "Хост не поддерживает профили аккаунтов. Обновите CanvasTTY на хосте." : "This host does not support account profiles. Update CanvasTTY on the host.") : !localAccountAllowed ? t(locale, "accountProfileLocalOnly") : undefined)}
            locale={locale} onChange={chooseAccount} />
        )}

        {local && !isTerminal && <div className="role-row" role="group" aria-label={t(locale, "launchRole")}>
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
          <button className="launch-submit" type="button" disabled={busy || endpointMissing || hostFolderMissing || targetMissing} onClick={() => void submit()}>
            {busy ? <span className="launch-submit__busy" /> : <UiIcon name="arrow" size={38} />}
          </button>
        </div>

        {local && role === "orchestrator" && (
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

        {local && !isDuoScoped && <LaunchOptionsSection provider={provider} locale={locale} onChange={changeLaunchOptions} onEnvironmentChange={changeEnvironment} />}

        {local && !isTerminal && profile !== "yolo" && profileNoteKey(provider, profile) && (
          <div className="role-note">
            <span>{t(locale, profileNoteKey(provider, profile)!)}</span>
            {profile !== "normal" && <span>{t(locale, isolationAvailable(settings, platform) ? "isolationNoteOn" : "isolationNoteOff")}</span>}
          </div>
        )}
        {local && profile === "yolo" && (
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
