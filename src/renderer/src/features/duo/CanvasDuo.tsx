import "./canvasDuo.css";
import { duoWorkspace, useDuoConnection } from "./duoWorkspaceRuntime";
import { createPortal } from "react-dom";
import { CanvasHudPanel } from "../workspace/CanvasHudPanel";
import { openHudDialog, useHudActionButton } from "../workspace/browserHudFocus";
import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import type { LocaleId } from "../../../../shared/contracts";
import {
  DUO_CURSOR_DESIGNS,
  DUO_CURSOR_NICKNAME_MAX_LENGTH,
  normalizeDuoCursorNickname,
  type DuoCommand,
  type DuoCursorDesign,
  type DuoReply,
  type DuoSnapshot,
  type DuoState
} from "../../../../shared/canvasDuo";
import { defaultDuoCursorDesign, duoCursorName, DuoCursorMark } from "./DuoCursorMark";
import { UiIcon } from "../../components/UiIcon";
import { useModalFocus } from "../../lib/useModalFocus";
import { Segmented } from "../settings/SettingsControls";

const EMPTY: DuoState = { role: "idle", invites: [], expiresAt: 0, available: [], selected: [], controlled: [], peer: false };
const DUO_BETA_NOTICE_KEY = "canvastty.duoBetaNoticeDismissed";

function isDuoBetaNoticeDismissed(): boolean {
  try {
    return window.localStorage.getItem(DUO_BETA_NOTICE_KEY) === "1";
  } catch {
    return false;
  }
}

function folderBasename(path: string): string {
  const cleaned = path.replace(/[\\/]+$/u, "");
  const index = Math.max(cleaned.lastIndexOf("/"), cleaned.lastIndexOf("\\"));
  return index >= 0 ? cleaned.slice(index + 1) || cleaned : cleaned;
}

export default function CanvasDuo({
  titlebarSlot,
  fullscreenHud = false,
  windowDialogOpen,
  locale,
  defaultSharedFolder = "",
  cursorDesign,
  cursorNickname = "",
  onCursorDesignChange,
  onCursorNicknameChange,
  onVisibilityChange
}: {
  titlebarSlot: HTMLDivElement | null;
  fullscreenHud?: boolean;
  windowDialogOpen: boolean;
  locale: LocaleId;
  defaultSharedFolder?: string;
  cursorDesign?: DuoCursorDesign;
  cursorNickname?: string;
  onCursorDesignChange(design: DuoCursorDesign): void;
  onCursorNicknameChange(nickname: string): void;
  onVisibilityChange(open: boolean): void;
}): React.JSX.Element {
  const ru = locale === "ru";
  const [open, setOpen] = useState(false);
  const [nicknameDraft, setNicknameDraft] = useState<string | null>(null);
  const [state, setState] = useState(EMPTY);
  const [snapshot, setSnapshot] = useState<DuoSnapshot | null>(null);
  const [selected, setSelected] = useState<string[]>([]);
  const [controlled, setControlled] = useState<string[]>([]);
  const [sharedFolders, setSharedFolders] = useState<string[]>(() => (defaultSharedFolder ? [defaultSharedFolder] : []));
  const [demoRole, setDemoRole] = useState<"guest" | "host">("guest");
  const [invite, setInvite] = useState("");
  const workspace = useDuoConnection();
  const [fullCanvas, setFullCanvas] = useState(true);
  const [manage, setManage] = useState(true);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [diagnosticStatus, setDiagnosticStatus] = useState("");
  const [copied, setCopied] = useState(false);
  const [betaNoticeOpen, setBetaNoticeOpen] = useState(false);
  const [betaNoticeDontRemind, setBetaNoticeDontRemind] = useState(false);
  const [chatOpen, setChatOpen] = useState(false);
  const [chatDraft, setChatDraft] = useState("");
  const [chatSending, setChatSending] = useState(false);
  const [chatReadCount, setChatReadCount] = useState(0);
  const chatListRef = useRef<HTMLDivElement>(null);
  const active = useRef(true);
  const { attach: attachLaunch, restore: restoreLaunchFocus } = useHudActionButton(open || windowDialogOpen);
  const openedFromLaunch = useRef(false);
  const betaPanel = useRef<HTMLDivElement>(null);
  const chatToggle = useRef<HTMLButtonElement>(null);
  const chatInput = useRef<HTMLInputElement>(null);
  const focusChat = useRef(false);
  const panel = useRef<HTMLElement>(null);
  const lastState = useRef(EMPTY);
  const initializedFolders = useRef(Boolean(defaultSharedFolder));

  useEffect(() => {
    if (!initializedFolders.current && defaultSharedFolder) {
      initializedFolders.current = true;
      setSharedFolders([defaultSharedFolder]);
    }
  }, [defaultSharedFolder]);

  const apply = (reply: DuoReply): void => {
    if (!active.current) return;
    duoWorkspace.publish(reply);
    const previous = lastState.current;
    lastState.current = reply.state;
    if (reply.state.role !== previous.role) {
      setSelected(reply.state.selected);
      setControlled(reply.state.controlled);
      setManage(reply.state.role === "idle" ? true : reply.state.manage === true);
      if (reply.state.role !== "idle") setFullCanvas(reply.state.fullCanvas === true);
      // Never copy the host's shared folder paths into a guest's local host-setup list.
      if (reply.state.role === "host" && reply.state.sharedFolders) {
        setSharedFolders(reply.state.sharedFolders.map(folder => folder.path));
      }
    } else if (reply.state.role === "host") {
      const removed = previous.selected.filter(id => !reply.state.selected.includes(id));
      const added = reply.state.selected.filter(id => !previous.selected.includes(id));
      if (removed.length || added.length) setSelected(ids => [...new Set([...ids.filter(id => !removed.includes(id)), ...added])]);
      const revoked = previous.controlled.filter(id => !reply.state.controlled.includes(id));
      const granted = reply.state.controlled.filter(id => !previous.controlled.includes(id));
      if (revoked.length || granted.length) setControlled(ids => [...new Set([...ids.filter(id => !revoked.includes(id)), ...granted])]);
      if (previous.manage && !reply.state.manage) setManage(false);
      const prevFoldersKey = (previous.sharedFolders ?? []).map(f => f.path).join("\n");
      const nextFoldersKey = (reply.state.sharedFolders ?? []).map(f => f.path).join("\n");
      if (reply.state.sharedFolders && prevFoldersKey !== nextFoldersKey) {
        setSharedFolders(reply.state.sharedFolders.map(folder => folder.path));
      }
    }
    setState(reply.state);
    if (reply.snapshot) setSnapshot(duoWorkspace.get().reply?.snapshot ?? reply.snapshot);
    if (reply.state.role === "idle") setSnapshot(null);
  };

  const changeOpen = (value: boolean): void => {
    if (!value) {
      setNicknameDraft(null);
      setBetaNoticeOpen(false);
    } else if (!isDuoBetaNoticeDismissed()) {
      setBetaNoticeDontRemind(false);
      setBetaNoticeOpen(true);
    }
    setOpen(value);
    onVisibilityChange(value);
  };

  const confirmBetaNotice = (): void => {
    if (betaNoticeDontRemind) {
      try {
        window.localStorage.setItem(DUO_BETA_NOTICE_KEY, "1");
      } catch {
        // Ignore storage errors in restricted environments.
      }
    }
    setBetaNoticeOpen(false);
  };

  useEffect(() => {
    active.current = true;
    void window.canvasTTY.duo.command({ action: "state" }).then(reply => {
      if (!active.current) return;
      apply(reply);
      setSelected(reply.state.selected);
      setControlled(reply.state.controlled);
    }).catch(e => {
      if (active.current) setError(String(e));
    });
    return () => { active.current = false; onVisibilityChange(false); };
  }, []);

  // Keep one focus trap across confirmation so the launcher is restored only on close.
  const dialogScope = useCallback((dialog: HTMLElement) => betaPanel.current ?? dialog, []);
  useModalFocus(panel, open, restoreLaunchFocus, dialogScope);
  useLayoutEffect(() => {
    if (open || !openedFromLaunch.current) return;
    openedFromLaunch.current = false;
    restoreLaunchFocus();
  }, [open, restoreLaunchFocus]);

  useEffect(() => {
    const receive = (): void => {
      void window.canvasTTY.duo.command({ action: "invitation" }).then(reply => {
        if (active.current && reply.invitation) { setInvite(reply.invitation); changeOpen(true); }
      }).catch(() => undefined);
    };
    const unsubscribe = window.canvasTTY.duo.onInvitation(receive);
    receive();
    return unsubscribe;
  }, []);

  const run = async (command: DuoCommand): Promise<boolean> => {
    if (busy && command.action !== "stop") return false;
    setBusy(true);
    setError("");
    try {
      if (command.action === "switch-canvas" && command.personal && workspace.connected) {
        void window.canvasTTY.duo.command({ action: "focus", design: cursorDesign, nickname: cursorNickname }).catch(() => undefined);
      }
      const reply = await window.canvasTTY.duo.command(command);
      apply(reply);
      if (command.action === "host" && reply.state.invites[0]) {
        const link = reply.state.invites[0];
        window.canvasTTY.clipboard.writeText(link);
        void navigator.clipboard?.writeText(link).catch(() => undefined);
        setCopied(true);
        setTimeout(() => setCopied(false), 2500);
      }
      if (command.action === "join" || command.action === "host" || command.action === "demo" || command.action === "switch-canvas") changeOpen(false);
      return true;
    } catch (e) {
      if (active.current) setError(e instanceof Error ? e.message : String(e));
      return false;
    } finally {
      if (active.current) setBusy(false);
    }
  };

  useEffect(() => {
    return window.canvasTTY.duo.onChanged(reply => { apply(reply); setError(reply.error ?? ""); });
  }, []);

  useEffect(() => {
    if (open) void window.canvasTTY.duo.command({ action: "state" }).then(apply).catch(e => setError(String(e)));
  }, [open]);

  const addSharedFolder = async (): Promise<void> => {
    try {
      const startPath = sharedFolders[sharedFolders.length - 1] || defaultSharedFolder || undefined;
      const picked = await window.canvasTTY.dialog.pickDirectory(startPath);
      if (!picked) return;
      initializedFolders.current = true;
      setError("");
      setSharedFolders(current => (current.includes(picked) ? current : [...current, picked]));
    } catch (e) {
      if (active.current) setError(e instanceof Error ? e.message : String(e));
    }
  };

  const removeSharedFolder = (folderPath: string): void => {
    initializedFolders.current = true;
    setSharedFolders(current => current.filter(item => item !== folderPath));
  };

  const shared = workspace.reply?.snapshot;
  const sharedActive = Boolean(workspace.reply && workspace.reply.state.role !== "idle");
  const isDemo = Boolean(state.demo);
  const status = isDemo ? (ru ? "Демо" : "Demo")
    : workspace.connected ? (ru ? "Подключено" : "Connected")
      : state.status === "waiting" ? (ru ? "Ожидаем гостя" : "Waiting for guest")
        : state.role === "idle" ? "" : (ru ? "Нет связи" : "Disconnected");
  const cursorDesignLabel = ru ? "Дизайн курсора" : "Cursor design";
  const selectedCursorDesign = cursorDesign ?? defaultDuoCursorDesign(state.role === "idle" ? demoRole : state.role);
  const nextNickname = normalizeDuoCursorNickname(nicknameDraft ?? cursorNickname) ?? "";
  const personal = state.personalCanvas === true;
  const sharedFullCanvas = sharedActive && !personal && workspace.reply?.state.fullCanvas === true;
  const launchLabel = status ? `Duo · ${status}` : "Duo";
  const participants = state.participants ?? shared?.participants;
  const hostName = participants?.host
    ?? (state.role === "host" && cursorNickname ? cursorNickname : (ru ? "Хост" : "Host"));
  const guestName = participants?.guest
    ?? (state.role === "guest" && cursorNickname
      ? cursorNickname
      : workspace.connected
        ? (ru ? "Гость" : "Guest")
        : null);
  const bannerStatus = workspace.connected
    ? (ru ? "Подключено" : "Connected")
    : state.status === "waiting"
      ? (ru ? "Ожидаем гостя" : "Waiting for guest")
      : (ru ? "Нет связи" : "Disconnected");
  const latency = state.latencyMs ?? shared?.latencyMs;
  const speedText = latency !== undefined
    ? `${latency} ms · ${state.connection || isDemo ? "P2P" : "LAN"}`
    : state.connection
      ? "Direct P2P"
      : workspace.connected
        ? "LAN"
        : "—";

  const myAuthor = state.role === "host" ? "host" : "guest";
  const allComments = workspace.reply?.snapshot?.comments ?? snapshot?.comments ?? [];
  const canvasChatMessages = allComments.filter(item => item.cardId === "canvas");
  const unreadChatCount = chatOpen ? 0 : Math.max(0, canvasChatMessages.length - chatReadCount);

  useEffect(() => {
    setChatOpen(false);
    setChatDraft("");
    setChatReadCount(0);
  }, [sharedActive, workspace.reply?.state.workspaceId]);

  const toggleChat = (): void => {
    focusChat.current = true;
    setChatOpen(value => !value);
  };
  useLayoutEffect(() => {
    if (!focusChat.current) return;
    focusChat.current = false;
    (chatOpen ? chatInput : chatToggle).current?.focus({ preventScroll: true });
  }, [chatOpen]);

  useEffect(() => {
    if (!chatOpen) return;
    setChatReadCount(canvasChatMessages.length);
    const list = chatListRef.current;
    if (list) list.scrollTop = list.scrollHeight;
  }, [chatOpen, canvasChatMessages.length]);

  const sendCanvasChat = async (): Promise<void> => {
    const text = chatDraft.trim();
    if (!text || chatSending || !sharedActive) return;
    setChatSending(true);
    try {
      const reply = await duoWorkspace.command({ action: "comment", cardId: "canvas", text });
      apply(reply);
      setChatDraft("");
    } catch (e) {
      if (active.current) setError(e instanceof Error ? e.message : String(e));
    } finally {
      if (active.current) setChatSending(false);
    }
  };

  const launch = (
    <button
      type="button"
      className="duo-launch"
      ref={attachLaunch}
      onClick={event => {
        if (open) changeOpen(false);
        else void openHudDialog(event.currentTarget, () => {
          openedFromLaunch.current = true;
          changeOpen(true);
        });
      }}
      aria-label={launchLabel}
      title={launchLabel}
      aria-haspopup="dialog"
      aria-expanded={open}
      aria-controls={open && !fullscreenHud && !titlebarSlot
        ? betaNoticeOpen ? "duo-beta-alert" : "canvas-duo-panel"
        : undefined}
    >
      <UiIcon name="app-window" size="1.05em" /><span>Duo</span>
      {status && <span className="duo-status-dot" data-connected={workspace.connected} aria-hidden="true" />}
    </button>
  );

  const workspaceId = state.workspaceId;
  const switchCanvas = state.role === "guest" && workspaceId && (
    <button
      type="button"
      className="duo-info-banner__btn duo-info-banner__btn--switch"
      disabled={busy}
      onClick={() => void run({ action: "switch-canvas", workspaceId, personal: !personal })}
      title={personal
        ? (ru ? "Открыть общий Canvas" : "Open the shared canvas")
        : (ru ? "Перейти на свой Canvas без отключения от Duo" : "Open your canvas and stay connected to Duo")}
    >
      {personal ? (ru ? "Вернуться в Duo" : "Return to Duo") : (ru ? "Мой Canvas" : "My canvas")}
    </button>
  );
  const banner = sharedActive && (personal ? (
    <aside className="duo-info-banner" role="status" aria-label={launchLabel}>
      <span className="duo-status-dot" data-connected={workspace.connected} title={bannerStatus} />
      {switchCanvas}
    </aside>
  ) : (
    <aside data-canvas-wheel-priority="local" className="duo-info-banner" role="status" aria-label={ru ? "Статус сессии Duo" : "Duo session status"}>
      <span className="duo-info-banner__item duo-info-banner__status">
        <span className="duo-status-dot" data-connected={workspace.connected} aria-hidden="true" />
        <span>{bannerStatus}</span>
      </span>
      <span className="duo-info-banner__sep" aria-hidden="true" />
      <span className="duo-info-banner__item duo-info-banner__metric" title={ru ? "Соединение и задержка" : "Connection and latency"}>
        {speedText}
      </span>
      <span className="duo-info-banner__sep" aria-hidden="true" />
      <span className="duo-info-banner__item">
        <small>{ru ? "Хост:" : "Host:"}</small>
        <b>{hostName}</b>
      </span>
      <span className="duo-info-banner__sep" aria-hidden="true" />
      <span className="duo-info-banner__item">
        <small>{ru ? "Гость:" : "Guest:"}</small>
        <b>{guestName ?? (ru ? "ожидание…" : "waiting…")}</b>
      </span>
      {workspace.error && (
        <>
          <span className="duo-info-banner__sep" aria-hidden="true" />
          <span className="duo-info-banner__error" role="alert">{workspace.error}</span>
        </>
      )}
      <span className="duo-info-banner__sep" aria-hidden="true" />
      {state.role === "host" && !isDemo && state.invites[0] && (
        <>
          <button
            type="button"
            className="duo-info-banner__btn"
            onClick={() => {
              const link = state.invites[0];
              if (!link) return;
              window.canvasTTY.clipboard.writeText(link);
              void navigator.clipboard?.writeText(link).catch(() => undefined);
              setCopied(true);
              setTimeout(() => setCopied(false), 2500);
            }}
            title={ru ? "Скопировать ссылку-приглашение" : "Copy invitation link"}
          >
            {copied ? (ru ? "Ссылка скопирована" : "Link copied") : (ru ? "Ссылка" : "Copy link")}
          </button>
          <span className="duo-info-banner__sep" aria-hidden="true" />
        </>
      )}
      {switchCanvas}
      <button
        type="button"
        className="duo-info-banner__btn duo-info-banner__btn--danger"
        onClick={() => void run({ action: "stop" })}
        title={ru ? "Отключиться от сессии" : "Disconnect from session"}
      >
        {ru ? "Отключиться" : "Disconnect"}
      </button>
    </aside>
  ));
  const chat = sharedActive && !personal && (
    <aside data-canvas-wheel-priority="local" onKeyDown={event => {
      if (!chatOpen || event.defaultPrevented || event.key !== "Escape") return;
      event.preventDefault();
      event.stopPropagation();
      toggleChat();
    }} className={`duo-chat duo-shared-comments ${chatOpen ? "duo-chat--open" : ""}`} aria-label={ru ? "Чат Duo" : "Duo chat"}>
      {!chatOpen ? (
        <button
          type="button"
          className="duo-chat__toggle"
          ref={chatToggle}
          onClick={toggleChat}
          aria-expanded={false}
        >
          <span className="duo-chat__toggle-dot" data-unread={unreadChatCount > 0} aria-hidden="true" />
          <span>{ru ? "Чат Duo" : "Duo Chat"}</span>
          {unreadChatCount > 0 && <span className="duo-chat__badge">{unreadChatCount}</span>}
        </button>
      ) : (
        <div className="duo-chat__panel" role="region" aria-label={ru ? "Чат Duo" : "Duo chat"}>
          <header className="duo-chat__header">
            <strong>{ru ? "Чат Duo" : "Duo Chat"}</strong>
            <button
              type="button"
              className="duo-chat__collapse"
              onClick={toggleChat}
              aria-label={ru ? "Свернуть чат" : "Collapse chat"}
              title={ru ? "Свернуть чат" : "Collapse chat"}
            >
              −
            </button>
          </header>
          <div ref={chatListRef} className="duo-chat__messages">
            {canvasChatMessages.length === 0 ? (
              <p className="duo-chat__empty">
                {ru ? "Сообщений пока нет. Напишите участнику прямо здесь." : "No messages yet. Say hi to your peer here."}
              </p>
            ) : (
              canvasChatMessages.map(msg => {
                const mine = msg.author === myAuthor;
                const sender = msg.author === "host" ? hostName : (guestName ?? (ru ? "Гость" : "Guest"));
                const time = new Date(msg.at).toLocaleTimeString(ru ? "ru-RU" : "en-US", { hour: "2-digit", minute: "2-digit" });
                return (
                  <div key={msg.id} className={`duo-chat__msg ${mine ? "duo-chat__msg--mine" : ""}`}>
                    <div className="duo-chat__meta">
                      <strong>{sender}</strong>
                      <time>{time}</time>
                    </div>
                    <p>{msg.text}</p>
                  </div>
                );
              })
            )}
          </div>
          <form
            className="duo-chat__form"
            onSubmit={event => {
              event.preventDefault();
              void sendCanvasChat();
            }}
          >
            <input
              aria-label={ru ? "Сообщение в чат Duo" : "Duo chat message"}
              placeholder={ru ? "Написать в чат…" : "Message…"}
              maxLength={1000}
              disabled={chatSending}
              ref={chatInput}
              value={chatDraft}
              onChange={event => setChatDraft(event.target.value)}
            />
            <button type="submit" className="duo-action duo-action--primary duo-action--compact" disabled={chatSending || !chatDraft.trim()}>
              {ru ? "→" : "→"}
            </button>
          </form>
        </div>
      )}
    </aside>
  );

  return (
    <>
      {sharedFullCanvas ? <CanvasHudPanel id="duo-footer" style={{ visibility: windowDialogOpen ? "hidden" : undefined }}>
        {banner}
      </CanvasHudPanel> : banner}
      {sharedFullCanvas ? <CanvasHudPanel id="duo-comments" style={{ display: windowDialogOpen ? "none" : undefined }}>
        {chat}
      </CanvasHudPanel> : chat}
      {fullscreenHud ? <CanvasHudPanel id="duo-launch" style={{ visibility: windowDialogOpen ? "hidden" : undefined }}>
        {launch}
      </CanvasHudPanel> : titlebarSlot ? createPortal(launch, titlebarSlot) : launch}

      {open && betaNoticeOpen && (
        <div
          className="dialog-backdrop duo-beta-alert-backdrop"
          onMouseDown={event => {
            if (event.target === event.currentTarget) changeOpen(false);
          }}
        >
          <div
            ref={betaPanel}
            id="duo-beta-alert"
            className="duo-beta-alert"
            role="alertdialog"
            aria-modal="true"
            aria-labelledby="duo-beta-alert-title"
            aria-describedby="duo-beta-alert-body"
            tabIndex={-1}
            onKeyDown={event => {
              if (event.key === "Escape") {
                event.stopPropagation();
                changeOpen(false);
              }
            }}
          >
            <div className="duo-beta-alert__head">
              <span className="duo-beta-alert__badge">BETA</span>
              <h3 id="duo-beta-alert-title">
                {ru ? "Canvas Duo — бета-версия" : "Canvas Duo — Beta Notice"}
              </h3>
            </div>
            <p id="duo-beta-alert-body" className="duo-beta-alert__body">
              {ru
                ? "Это бета-версия Canvas Duo, и мы не несём ответственности за сохранность и безопасность файлов. Любой, кому вы дали доступ в Duo, может управлять вашими агентами, терминалом и выбранными папками. В дальнейшем безопасность и контроль доступа будут дорабатываться."
                : "This is a beta version of Canvas Duo, and we are not responsible for the safety or security of your files. Anyone you grant access to in Duo can control your agents, terminals, and shared folders. Access controls and isolation will continue to be improved in future updates."}
            </p>
            <label className="duo-beta-alert__check">
              <input
                type="checkbox"
                checked={betaNoticeDontRemind}
                onChange={event => setBetaNoticeDontRemind(event.currentTarget.checked)}
              />
              <span>{ru ? "Не напоминать больше" : "Don't remind me again"}</span>
            </label>
            <div className="duo-beta-alert__actions">
              <button type="button" className="duo-action" onClick={() => changeOpen(false)}>
                {ru ? "Отмена" : "Cancel"}
              </button>
              <button type="button" className="duo-action duo-action--primary" autoFocus onClick={confirmBetaNotice}>
                {ru ? "Понятно, продолжить" : "Understood, continue"}
              </button>
            </div>
          </div>
        </div>
      )}

      {open && (
        <div
          inert={betaNoticeOpen}
          className="dialog-backdrop duo-backdrop"
          onMouseDown={event => {
            if (event.target === event.currentTarget) changeOpen(false);
          }}
        >
          <section
            ref={panel}
            id="canvas-duo-panel"
            className="settings-panel settings-panel--open duo-panel"
            role="dialog"
            aria-labelledby="canvas-duo-title"
            aria-modal="true"
            tabIndex={-1}
            onKeyDown={event => { if (event.key === "Escape") { event.stopPropagation(); changeOpen(false); } }}
          >
            <header className="settings-panel__header">
              <h2 id="canvas-duo-title">Canvas Duo</h2>
              {status && <span className="duo-status" role="status"><span className="duo-status-dot" data-connected={workspace.connected} />{status}</span>}
              <button className="settings-panel__close" type="button" onClick={() => changeOpen(false)} aria-label={ru ? "Закрыть" : "Close"}>
                <UiIcon name="close" size="1.05em" />
              </button>
            </header>

            <div className="settings-panel__content duo-panel__body" data-role={state.role}>
              {switchCanvas && (
                <section className="duo-section">
                  <p>{personal
                    ? (ru ? "Открыт ваш Canvas. Подключение к Duo сохранено." : "Your canvas is open. Duo is still connected.")
                    : (ru ? "Можно работать на своём Canvas и вернуться в Duo без повторного подключения." : "Work on your own canvas and return to Duo without reconnecting.")}</p>
                  {switchCanvas}
                </section>
              )}
              {state.role === "guest" && state.fullCanvas && (
                <section className="duo-section">
                  <h3>{ru ? "Доступ к холсту" : "Canvas access"}</h3>
                  <p className="duo-muted">
                    {state.manage && workspace.connected
                      ? (ru ? "Хост разрешил управление. Терминалы и файлы открываются в выбранных хостом папках." : "Host control enabled. Terminals and files stay inside the host's shared folders.")
                      : (ru ? "Только просмотр. Управление может разрешить хост." : "View only. The host can grant control.")}
                  </p>
                  {state.sharedFolders && state.sharedFolders.length > 0 && (
                    <div className="duo-shared-folders">
                      <small className="duo-muted">{ru ? "Доступные папки хоста" : "Shared host folders"}</small>
                      <div className="duo-shared-folders__list">
                        {state.sharedFolders.map(folder => (
                          <span className="duo-shared-folder-chip" key={folder.path} title={folder.path}>
                            <UiIcon name="folder" size={13} />
                            <span>{folder.label}</span>
                          </span>
                        ))}
                      </div>
                    </div>
                  )}
                </section>
              )}

              {state.role !== "guest" && (
                <section className="duo-setup duo-section">
                  <h3>{state.role === "idle" ? (ru ? "Пригласить гостя" : "Invite a guest") : (ru ? "Доступ гостя" : "Guest access")}</h3>
                  {state.role === "idle" && (
                    <div className="duo-sharing-scope" role="group" aria-label={ru ? "Что увидит гость" : "What the guest can see"}>
                      <Segmented
                        value={fullCanvas ? "canvas" : "terminals"}
                        disabled={busy}
                        options={[["canvas", ru ? "Весь холст" : "Entire canvas"], ["terminals", ru ? "Терминалы" : "Terminals"]]}
                        onChange={value => setFullCanvas(value === "canvas")}
                      />
                    </div>
                  )}
                  {fullCanvas && (
                    <p className="duo-muted">
                      {ru ? "Гость увидит холст и получит доступ только к выбранным ниже папкам." : "The guest sees the canvas and can only browse the folders selected below."}
                    </p>
                  )}
                  {!fullCanvas && !state.available.length && (
                    <p className="duo-muted">{ru ? "Откройте терминал, чтобы поделиться им." : "Open a terminal to share it."}</p>
                  )}
                  {!fullCanvas && state.available.map(card => (
                    <div className="duo-choice" key={card.id}>
                      <label>
                        <input
                          type="checkbox"
                          checked={selected.includes(card.id)}
                          disabled={busy || (!selected.includes(card.id) && selected.length >= 8)}
                          onChange={e => {
                            const checked = e.currentTarget.checked;
                            setSelected(ids => checked ? [...ids, card.id] : ids.filter(id => id !== card.id));
                            if (!checked) setControlled(ids => ids.filter(id => id !== card.id));
                          }}
                        />
                        {card.title}
                      </label>
                      <label>
                        <input
                          type="checkbox"
                          checked={controlled.includes(card.id)}
                          disabled={busy || !selected.includes(card.id)}
                          onChange={e => {
                            const checked = e.currentTarget.checked;
                            setControlled(ids => checked ? [...ids, card.id] : ids.filter(id => id !== card.id));
                          }}
                        />
                        {ru ? "Разрешить ввод" : "Allow input"}
                      </label>
                    </div>
                  ))}
                  {fullCanvas && (
                    <div className="duo-shared-folders">
                      <div className="duo-shared-folders__header">
                        <small className="duo-muted">{ru ? "Доступные папки для файлов и терминалов" : "Shared folders for files & terminals"}</small>
                        <button type="button" className="duo-action duo-action--compact" disabled={busy} onClick={() => void addSharedFolder()}>
                          <UiIcon name="folder" size={14} />{ru ? "Добавить папку" : "Add folder"}
                        </button>
                      </div>
                      {sharedFolders.length === 0 ? (
                        <p className="duo-muted">{ru ? "Папки не выбраны — доступ к файлам будет закрыт." : "No folders selected — file access stays closed."}</p>
                      ) : (
                        <div className="duo-shared-folders__list">
                          {sharedFolders.map(folderPath => (
                            <span className="duo-shared-folder-chip" key={folderPath} title={folderPath}>
                              <UiIcon name="folder" size={13} />
                              <span className="duo-shared-folder-chip__text">
                                <b>{folderBasename(folderPath)}</b>
                                <small>{folderPath}</small>
                              </span>
                              <button
                                type="button"
                                aria-label={ru ? "Убрать папку" : "Remove folder"}
                                disabled={busy}
                                onClick={() => removeSharedFolder(folderPath)}
                              >
                                <UiIcon name="close" size="0.82em" />
                              </button>
                            </span>
                          ))}
                        </div>
                      )}
                    </div>
                  )}
                  <label className="duo-manage">
                    <input type="checkbox" checked={manage} disabled={busy} onChange={e => setManage(e.target.checked)} />
                    <span>
                      {ru ? "Разрешить управление" : "Allow control"}
                      <small className="duo-muted">{ru ? "Действия выполняются на компьютере хоста в рамках выбранных папок." : "Actions run on the host computer within the selected folders."}</small>
                    </span>
                  </label>
                  <button
                    type="button"
                    className="duo-action duo-action--primary"
                    disabled={busy || (!fullCanvas && selected.length === 0)}
                    onClick={() => void run({
                      action: state.role === "host" ? (isDemo ? "demo-switch" : "select") : "host",
                      ...(isDemo
                        ? { manage, sharedFolders }
                        : {
                            selected: fullCanvas ? [] : selected,
                            controlled: fullCanvas ? [] : controlled,
                            manage,
                            ...(fullCanvas ? { sharedFolders } : {}),
                            ...(state.role === "idle" ? { fullCanvas, documentSync: fullCanvas, cursorDesign: selectedCursorDesign, cursorNickname: nextNickname || undefined } : {})
                          })
                    } as DuoCommand)}
                  >
                    {state.role === "host" ? (ru ? "Применить доступ" : "Apply access") : (ru ? "Создать и скопировать ссылку" : "Create and copy link")}
                  </button>
                </section>
              )}

              {state.role === "idle" && (
                <div className="duo-idle-right">
                  <form
                    className="duo-join duo-section"
                    onSubmit={e => {
                      e.preventDefault();
                      if (invite && !busy) void run({ action: "join", invite, cursorDesign: selectedCursorDesign, cursorNickname: nextNickname || undefined });
                    }}
                  >
                    <h3>{ru ? "Подключиться по ссылке" : "Join with a link"}</h3>
                    <label>
                      {ru ? "Ссылка-приглашение" : "Invitation link"}
                      <input
                        autoComplete="off"
                        spellCheck={false}
                        value={invite}
                        onChange={e => setInvite(e.target.value.trim())}
                        maxLength={1800}
                        placeholder={ru ? "Вставьте ссылку-приглашение" : "Paste invitation link"}
                      />
                    </label>
                    <button className="duo-action duo-action--primary" disabled={busy || !invite}>
                      {ru ? "Подключиться" : "Connect"}
                    </button>
                  </form>

                  <section className="duo-demo-card duo-section">
                    <div className="duo-demo-card__head">
                      <h3>{ru ? "Demo-режим Duo" : "Duo Demo mode"}</h3>
                      <span className="duo-demo-badge">LOCAL</span>
                    </div>
                    <p className="duo-muted">
                      {ru
                        ? "Запустите локальное превью Duo без подключения друга: симулированный курсор собеседника, ваш выбранный курсор, запуск терминалов из Home и ограничение папок."
                        : "Preview the full Duo UX locally without a friend: simulated peer cursor, your custom cursor, HomeZone launches, and shared-folder scoping."}
                    </p>
                    <Segmented
                      value={demoRole}
                      disabled={busy}
                      options={[
                        ["guest", ru ? "Как гость" : "As guest"],
                        ["host", ru ? "Как хост" : "As host"]
                      ]}
                      onChange={value => setDemoRole(value === "host" ? "host" : "guest")}
                    />
                    <button
                      type="button"
                      className="duo-action duo-action--primary"
                      disabled={busy}
                      onClick={() => void run({
                        action: "demo",
                        demoRole,
                        sharedFolders,
                        manage,
                        cursorDesign: selectedCursorDesign,
                        cursorNickname: nextNickname || undefined
                      })}
                    >
                      <UiIcon name="app-window" size="1em" />
                      {ru ? "Запустить Demo-режим" : "Start Demo mode"}
                    </button>
                  </section>
                </div>
              )}

              {state.role === "host" && !isDemo && (
                <section className="duo-section">
                  <h3>{ru ? "Приглашение" : "Invitation"}</h3>
                  <p className="duo-muted">
                    {ru ? "Ссылка действует до" : "Link expires at"}{" "}
                    {new Date(state.expiresAt).toLocaleTimeString(ru ? "ru-RU" : "en-US", { hour: "2-digit", minute: "2-digit" })}
                  </p>
                  {state.invites.map(code => (
                    <div className="duo-invite-row" key={code}>
                      <input aria-label={ru ? "Ссылка-приглашение" : "Invitation link"} readOnly value={code} onFocus={e => e.currentTarget.select()} />
                      <button
                        type="button"
                        className="duo-action"
                        onClick={() => {
                          window.canvasTTY.clipboard.writeText(code);
                          setCopied(true);
                          setTimeout(() => setCopied(false), 2000);
                        }}
                      >
                        <UiIcon name={copied ? "done" : "copy"} size="1em" />
                        {copied ? (ru ? "Скопировано" : "Copied") : (ru ? "Копировать" : "Copy")}
                      </button>
                    </div>
                  ))}
                </section>
              )}

              <section className="duo-cursor-design duo-section">
                <h3 id="duo-cursor-design-title">{cursorDesignLabel}</h3>
                <p className="duo-muted">
                  {ru ? "Выбранный курсор заменяет системный курсор на холсте в режиме Duo." : "The selected cursor replaces your system cursor on the canvas in Duo mode."}
                </p>
                <form
                  className="duo-input duo-cursor-nickname"
                  onSubmit={event => {
                    event.preventDefault();
                    if (nextNickname === cursorNickname) return;
                    setNicknameDraft(nextNickname);
                    onCursorNicknameChange(nextNickname);
                  }}
                >
                  <label>
                    {ru ? "Твой ник" : "Your nickname"}
                    <input
                      autoComplete="off"
                      maxLength={DUO_CURSOR_NICKNAME_MAX_LENGTH}
                      dir="auto"
                      value={nicknameDraft ?? cursorNickname}
                      onChange={event => setNicknameDraft(event.target.value)}
                    />
                  </label>
                  <button type="submit" className="duo-action" disabled={nextNickname === cursorNickname}>
                    {ru ? "Сохранить" : "Save"}
                  </button>
                </form>
                <div className="duo-cursor-design__grid" role="group" aria-labelledby="duo-cursor-design-title">
                  {DUO_CURSOR_DESIGNS.map(design => (
                    <button
                      type="button"
                      key={design}
                      className="duo-cursor-design__option"
                      aria-pressed={selectedCursorDesign === design}
                      onClick={() => onCursorDesignChange(design)}
                    >
                      <DuoCursorMark design={design} />
                      <span>{duoCursorName(design, locale)}</span>
                    </button>
                  ))}
                </div>
              </section>

              {error && <p role="alert" className="duo-error">{error}</p>}
            </div>

            <footer className="duo-panel__footer">
              <div className="duo-diagnostics">
                <button
                  type="button"
                  className="duo-action"
                  title={ru ? "Журнал подключения без приглашений, адресов и содержимого холста" : "Connection log without invitations, addresses, or canvas content"}
                  onClick={() => {
                    void window.canvasTTY.duo.diagnostics().then(report => {
                      window.canvasTTY.clipboard.writeText(JSON.stringify(report, null, 2));
                      setDiagnosticStatus(ru ? "Диагностика скопирована" : "Diagnostics copied");
                    }).catch(() => setDiagnosticStatus(ru ? "Не удалось получить диагностику" : "Could not read diagnostics"));
                  }}
                >
                  <UiIcon name="copy" size="1em" />{ru ? "Скопировать диагностику" : "Copy diagnostics"}
                </button>
                <small className="duo-muted" role="status">{diagnosticStatus}</small>
              </div>
              {state.connection && <small className="duo-muted">{ru ? "Прямое зашифрованное соединение" : "Direct encrypted connection"}</small>}
              {(state.role !== "idle" || busy) && (
                <button type="button" className="duo-stop duo-action duo-action--danger" onClick={() => void run({ action: "stop" })}>
                  {state.role === "idle" ? (ru ? "Отменить" : "Cancel") : isDemo ? (ru ? "Выйти из демо" : "Exit demo") : (ru ? "Отключиться" : "Disconnect")}
                </button>
              )}
            </footer>
          </section>
        </div>
      )}
    </>
  );
}
