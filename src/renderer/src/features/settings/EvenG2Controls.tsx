import { useEffect, useRef, useState } from "react";
import type { LocaleId } from "../../../../shared/contracts";
import type {
  EvenG2Config,
  EvenG2State,
  EvenG2Command,
} from "../../../../shared/evenG2";
import { UiIcon } from "../../components/UiIcon";
import { t } from "../../lib/i18n";
import { pollWhileOpen } from "./settingsPolling";
import "./evenG2Controls.css";

const USB_ORIGIN = "http://127.0.0.1:3481";
const isUsbOrigin = (origin: string): boolean => origin === USB_ORIGIN;
const isTailscaleOrigin = (origin: string): boolean =>
  /^https:\/\/[a-z0-9](?:[a-z0-9-]*[a-z0-9])?\.[a-z0-9](?:[a-z0-9-]*[a-z0-9])?\.ts\.net$/.test(origin);

export type CompanionSettingsMode = "glasses" | "web" | "usb";
type Stage = "overview" | "transport" | "web" | "scope" | "pair";

function resolveBackendMode(publicOrigin: string): CompanionSettingsMode {
  if (isUsbOrigin(publicOrigin)) return "usb";
  if (isTailscaleOrigin(publicOrigin)) return "web";
  return "glasses";
}

function GlassesIcon(): React.JSX.Element {
  return (
    <svg
      width="34"
      height="22"
      viewBox="0 0 34 22"
      fill="none"
      aria-hidden="true"
    >
      <rect
        x="1"
        y="8"
        width="13"
        height="11"
        rx="4"
        stroke="currentColor"
        strokeWidth="2"
      />
      <rect
        x="20"
        y="8"
        width="13"
        height="11"
        rx="4"
        stroke="currentColor"
        strokeWidth="2"
      />
      <path
        d="M14 12C16 10 18 10 20 12M2 9L5 2M32 9L29 2"
        stroke="currentColor"
        strokeWidth="2"
      />
    </svg>
  );
}

export function EvenG2Controls({
  locale,
  open = true,
  mode = "glasses",
}: {
  locale: LocaleId;
  open?: boolean;
  mode?: CompanionSettingsMode;
}): React.JSX.Element {
  const isBrowserMode = mode !== "glasses";
  const isUsbMode = mode === "usb";
  const isTailscaleMode = mode === "web";
  const [state, setState] = useState<EvenG2State | null>(null);
  const [draft, setDraft] = useState<EvenG2Config | null>(null);
  const [editing, setEditing] = useState(false);
  const [stage, setStage] = useState<Stage>("overview");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [revoke, setRevoke] = useState<string | null>(null);
  const panelRef = useRef<HTMLElement>(null);
  const initialized = useRef(false);
  const pairRequested = useRef(false);
  const preparingSpeech = useRef(false);

  useEffect(() => {
    if (stage === "overview") return;
    if (mode === "usb") {
      panelRef.current?.scrollIntoView?.({ block: "start" });
    } else if (panelRef.current?.parentElement) {
      panelRef.current.parentElement.scrollTop = 0;
    }
  }, [stage, mode]);

  useEffect(() => {
    let active = true;
    const read = () =>
      window.canvasTTY.evenG2
        .state()
        .then((next) => {
          if (!active) return;
          setState(next);
          if (
            preparingSpeech.current &&
            next.speechSetup?.phase === "ready" &&
            next.config.speechExecutable.endsWith("canvastty-speech")
          ) {
            preparingSpeech.current = false;
            setDraft((previous) =>
              previous
                ? {
                    ...previous,
                    speechExecutable: next.config.speechExecutable,
                    speechModel: next.config.speechModel,
                  }
                : next.config,
            );
          }
          if (!initialized.current) {
            setDraft(next.config);
            initialized.current = true;
          }
        })
        .catch(() => {
          if (active)
            setError(
              t(locale, "evenG2ConnectionSettingsUnavailable"),
            );
        });
    const stop = pollWhileOpen(open, 1500, read);
    return () => {
      active = false;
      stop();
    };
  }, [locale, open]);

  useEffect(() => {
    if (
      stage === "pair" &&
      state?.config.enabled &&
      resolveBackendMode(state.config.publicOrigin) === mode &&
      state.transport.ready &&
      !state.pairing &&
      !pairRequested.current &&
      !busy
    ) {
      pairRequested.current = true;
      void command({ type: "begin-pairing" });
    }
  }, [stage, state, busy, mode]);

  async function command(value: EvenG2Command): Promise<EvenG2State | null> {
    setBusy(true);
    setError("");
    try {
      const next = await window.canvasTTY.evenG2.command(value);
      setState(next);
      return next;
    } catch {
      setError(
        t(locale, "evenG2TheActionWasNotCompleted"),
      );
      return null;
    } finally {
      setBusy(false);
    }
  }

  async function refresh(): Promise<void> {
    const next = await command({ type: "refresh" });
    if (next)
      setDraft((previous) =>
        previous
          ? {
              ...previous,
              interfaceName:
                previous.interfaceName ||
                next.transport.addresses[0]?.name ||
                "",
            }
          : next.config,
      );
  }

  async function saveAndPair(): Promise<void> {
    if (!draft) return;
    const nextConfig: EvenG2Config = isUsbMode
      ? {
          ...draft,
          enabled: true,
          interfaceName: "",
          allowBrowser: false,
          publicOrigin: USB_ORIGIN,
        }
      : isTailscaleMode
        ? {
            ...draft,
            enabled: true,
            interfaceName: "",
            allowBrowser: false,
          }
        : {
            ...draft,
            enabled: true,
            publicOrigin: "",
          };
    const next = await command({
      type: "configure",
      config: nextConfig,
    });
    if (next) {
      setDraft(next.config);
      if (!editing) pairRequested.current = false;
      setStage(editing ? "overview" : "pair");
    }
  }

  async function cancel(): Promise<void> {
    if (state?.pairing) {
      await command({ type: "cancel-pairing" });
    }
    setStage("overview");
  }

  const patch = (value: Partial<EvenG2Config>) =>
    setDraft((previous) => (previous ? { ...previous, ...value } : previous));

  if (!state || !draft)
    return (
      <section className={isUsbMode ? "g2-controls g2-controls--embedded" : "g2-controls"} ref={panelRef}>
        {isUsbMode && <p className="g2-section-label">{t(locale, "usbCompanionSection")}</p>}
        <section className="g2-settings">
          <h3>
            {isUsbMode
              ? t(locale, "webCompanionUsbCardTitle")
              : isTailscaleMode
                ? t(locale, "webCompanion")
                : "Even G2"}
          </h3>
          <p>{error || t(locale, "evenG2LoadingConnectionSettings")}</p>
        </section>
      </section>
    );

  const activePeers = state.peers.filter(
    (peer) => Date.now() - peer.lastSeen < 12000,
  );
  const selected = state.transport.addresses.find(
    (address) => address.name === draft.interfaceName,
  );
  const backendMode = resolveBackendMode(state.config.publicOrigin);
  const currentModeActive = backendMode === mode;
  const currentModeEnabled = currentModeActive && state.config.enabled;
  const currentModeOnline = currentModeEnabled && activePeers.length > 0;
  const otherModeEnabled = !currentModeActive && state.config.enabled;
  const draftOriginValid = isUsbMode
    ? isUsbOrigin(draft.publicOrigin)
    : isTailscaleMode
      ? isTailscaleOrigin(draft.publicOrigin)
      : true;

  const statusLabel = currentModeOnline
    ? t(locale, "evenG2Connected")
    : currentModeEnabled
      ? t(locale, "evenG2Enabled")
      : t(locale, "evenG2Off");

  const startGlassesConnect = async (): Promise<void> => {
    setEditing(false);
    pairRequested.current = false;
    if (backendMode !== "glasses") {
      setDraft({ ...state.config, publicOrigin: "", interfaceName: "" });
      setStage("transport");
      void refresh();
      return;
    }
    if (state.speech?.available === false && state.speechSetup?.supported) {
      setDraft({ ...state.config, publicOrigin: "" });
      setStage("scope");
      return;
    }
    const configured = state.config.sessionIds.length > 0 || (state.config.allowCreate && !!state.config.workspace);
    if (configured && state.config.enabled && state.transport.ready) {
      setDraft({ ...state.config, publicOrigin: "" });
      setStage("pair");
    } else if (configured) {
      const next = await command({
        type: "configure",
        config: { ...state.config, enabled: true, publicOrigin: "" },
      });
      if (next) {
        setDraft(next.config);
        setStage("pair");
      }
    } else {
      setDraft({ ...state.config, publicOrigin: "" });
      setStage("scope");
      void refresh();
    }
  };

  const openGlassesNetwork = (): void => {
    setEditing(false);
    pairRequested.current = false;
    setDraft({
      ...state.config,
      publicOrigin: "",
      interfaceName: backendMode === "glasses" ? state.config.interfaceName : "",
    });
    setStage("transport");
    void refresh();
  };

  const openTailscaleSetup = (): void => {
    setEditing(false);
    pairRequested.current = false;
    setDraft({
      ...state.config,
      interfaceName: "",
      allowBrowser: false,
      publicOrigin: isTailscaleOrigin(state.config.publicOrigin) ? state.config.publicOrigin : "",
    });
    setStage("web");
  };

  const openUsbSetup = (): void => {
    setEditing(false);
    pairRequested.current = false;
    setDraft({
      ...state.config,
      interfaceName: "",
      allowBrowser: false,
      publicOrigin: USB_ORIGIN,
    });
    setStage("web");
  };

  const startBrowserConnect = async (): Promise<void> => {
    setEditing(false);
    pairRequested.current = false;
    const configured = state.config.sessionIds.length > 0 || (state.config.allowCreate && !!state.config.workspace);
    const origin = isUsbMode ? USB_ORIGIN : state.config.publicOrigin;
    if (configured && currentModeEnabled && state.transport.ready) {
      setDraft({ ...state.config, interfaceName: "", allowBrowser: false, publicOrigin: origin });
      setStage("pair");
    } else if (configured) {
      const next = await command({
        type: "configure",
        config: { ...state.config, enabled: true, interfaceName: "", allowBrowser: false, publicOrigin: origin },
      });
      if (next) {
        setDraft(next.config);
        setStage("pair");
      }
    } else {
      setDraft({ ...state.config, interfaceName: "", allowBrowser: false, publicOrigin: origin });
      setStage("scope");
    }
  };

  const connectionControls = (
    <>
      {state.peers.map((peer) => (
        <div className="g2-peer" key={peer.id}>
          <div className="g2-peer__top">
            <div>
              <strong>{peer.name}</strong>
              <p>
                {isBrowserMode
                  ? Date.now() - peer.lastSeen < 12000
                    ? t(locale, "webCompanionBrowserConnected")
                    : t(locale, "webCompanionBrowserDisconnected")
                  : Date.now() - peer.lastSeen < 12000
                    ? t(locale, "evenG2EvenAppIsOnline")
                    : t(locale, "evenG2WaitingForEvenApp")}
              </p>
            </div>
            <button
              onClick={() => {
                setEditing(true);
                setDraft({
                  ...state.config,
                  sessionIds: [...peer.grant.sessionIds],
                });
                setStage("scope");
              }}
            >
              {t(locale, "evenG2ManageAccess")}
            </button>
          </div>
          {!isBrowserMode && (
            <div className="g2-checks">
              <span>
                <i className={peer.telemetry?.display === "confirmed" ? "pass" : ""} />
                {t(locale, "evenG2Display")}:{" "}
                {peer.telemetry?.display === "confirmed"
                  ? t(locale, "evenG2Acknowledged")
                  : t(locale, "evenG2NotChecked")}
              </span>
              <span>
                <i className={peer.telemetry?.microphone === "off" && peer.telemetry.audioBytes > 0 ? "pass" : ""} />
                {t(locale, "evenG2Microphone")}:{" "}
                {peer.telemetry?.microphone === "unknown"
                  ? t(locale, "evenG2Unconfirmed")
                  : peer.telemetry?.audioBytes
                    ? t(locale, "evenG2AudioReceived")
                    : t(locale, "evenG2NotChecked")}
              </span>
            </div>
          )}
          {peer.telemetry?.error && (
            <p className="g2-settings__error" role="status">{peer.telemetry.error}</p>
          )}
          {!!peer.telemetry?.diagnostics?.length && (
            <details>
              <summary>{t(locale, "evenG2DeviceDiagnostics")}</summary>
              <pre style={{ whiteSpace: "pre-wrap", fontSize: 11, overflowWrap: "anywhere" }}>
                {peer.telemetry.diagnostics.join("\n")}
              </pre>
            </details>
          )}
          {!isBrowserMode && <p className="g2-muted">{t(locale, "evenG2InEvenAppOpenSettings")}</p>}
          {revoke === peer.id ? (
            <div className="g2-actions">
              <span>{t(locale, "evenG2RevokeThisDeviceSAccess")}</span>
              <button onClick={() => setRevoke(null)}>{t(locale, "evenG2Cancel")}</button>
              <button
                className="g2-danger"
                onClick={() =>
                  void command({ type: "revoke", id: peer.id }).then(() => setRevoke(null))
                }
              >
                {t(locale, "evenG2Revoke")}
              </button>
            </div>
          ) : (
            <button className="g2-link" onClick={() => setRevoke(peer.id)}>
              {t(locale, "evenG2DisconnectDevice")}
            </button>
          )}
        </div>
      ))}
      {currentModeEnabled && (
        <button
          className="g2-link"
          disabled={busy}
          onClick={() =>
            void command({ type: "configure", config: { ...state.config, enabled: false } }).then((next) => {
              if (next) setDraft(next.config);
            })
          }
        >
          {isUsbMode
            ? t(locale, "usbCompanionTurnOff")
            : isTailscaleMode
              ? t(locale, "webCompanionTurnOff")
              : t(locale, "evenG2TurnOffEvenG2Integration")}
        </button>
      )}
      {isBrowserMode && currentModeActive && (
        <button
          className="g2-link"
          disabled={busy}
          onClick={() =>
            void command({ type: "configure", config: { ...state.config, enabled: false, publicOrigin: "" } })
              .then((next) => {
                if (next) setDraft(next.config);
              })
          }
        >
          {isUsbMode ? t(locale, "usbCompanionOptOut") : t(locale, "webCompanionOptOut")}
        </button>
      )}
    </>
  );

  const wizardSteps: Array<[Stage, string]> = isUsbMode
    ? [
        ["web", t(locale, "usbCompanionStepSetup")],
        ["scope", t(locale, "evenG2Access")],
        ["pair", t(locale, "evenG2Connect")],
      ]
    : isTailscaleMode
      ? [
          ["web", t(locale, "webCompanionStepAddress")],
          ["scope", t(locale, "evenG2Access")],
          ["pair", t(locale, "evenG2Connect")],
        ]
      : [
          ["transport", t(locale, "evenG2Connection")],
          ["scope", t(locale, "evenG2Access")],
          ["pair", t(locale, "evenG2Connect")],
        ];

  const renderWizard = (): React.JSX.Element => (
    <section
      className="g2-settings"
      aria-label={isUsbMode ? t(locale, "webCompanionUsbCardTitle") : isTailscaleMode ? t(locale, "webCompanion") : "Even G2"}
    >
      <header className="g2-settings__heading">
        <span className="g2-settings__icon">
          {isUsbMode
            ? <UiIcon name="terminal" size={30} />
            : isTailscaleMode
              ? <UiIcon name="browser" size={30} />
              : <GlassesIcon />}
        </span>
        <div>
          <span className="g2-settings__eyebrow">
            {isUsbMode
              ? t(locale, "webCompanionUsbEyebrow")
              : isTailscaleMode
                ? t(locale, "webCompanion").toUpperCase()
                : "EVEN G2"}
          </span>
          <h3>
            {isUsbMode
              ? t(locale, "webCompanionUsbCardTitle")
              : isTailscaleMode
                ? t(locale, "webCompanionTitle")
                : t(locale, "evenG2YourSessionsOnYourGlasses")}
          </h3>
          <p>
            {isUsbMode
              ? t(locale, "webCompanionUsbSubtitle")
              : isTailscaleMode
                ? t(locale, "webCompanionSubtitle")
                : t(locale, "evenG2ReadResponsesSpeakToAn")}
          </p>
        </div>
        <span className={"g2-settings__status " + (currentModeOnline ? "is-online" : "")}>
          {statusLabel}
        </span>
      </header>
      {error && (
        <p className="g2-settings__error" role="alert">
          {error}
        </p>
      )}
      <nav className="g2-steps" aria-label={t(locale, "evenG2ConnectionSteps")}>
        {wizardSteps.map(([id, label], index) => {
          const pairDisabled =
            !currentModeEnabled ||
            (isBrowserMode
              ? !draftOriginValid || draft.publicOrigin !== state.config.publicOrigin
              : draft.interfaceName !== state.config.interfaceName);
          const scopeDisabled = isBrowserMode
            ? !draftOriginValid
            : stage === "transport" && !selected;
          return (
            <button
              key={id}
              className={stage === id ? "active" : ""}
              disabled={busy || (id === "pair" && pairDisabled) || (id === "scope" && scopeDisabled)}
              onClick={() => {
                setStage(id);
                if (id === "transport") void refresh();
              }}
            >
              <b>{index + 1}</b>
              {label}
            </button>
          );
        })}
      </nav>

      {stage === "web" && isBrowserMode && (
        <div className="g2-settings__body">
          <h4>{t(locale, isUsbMode ? "webCompanionUsbTitle" : "webCompanionSetupTitle")}</h4>
          {isUsbMode ? (
            <>
              <p>{t(locale, "webCompanionUsbWarning")}</p>
              <p>
                {t(locale, "webCompanionUsbEnable")} <code>adb devices</code>.{" "}
                {t(locale, "webCompanionUsbRun")} <code>adb reverse tcp:3481 tcp:3481</code>.
              </p>
              <p>
                {t(locale, "webCompanionUsbRemove")} <code>adb reverse --remove tcp:3481</code>.
              </p>
            </>
          ) : (
            <>
              <p>{t(locale, "webCompanionServeWarning")}</p>
              <p>
                {t(locale, "webCompanionRunOnHost")} <code>tailscale serve --bg 3481</code>{" "}
                {t(locale, "webCompanionCheckStatus")} <code>tailscale serve status</code>.{" "}
                {t(locale, "webCompanionEnterOrigin")}
              </p>
            </>
          )}
          <label>
            {t(locale, isUsbMode ? "webCompanionUsbOriginLabel" : "webCompanionOriginLabel")}
            <input
              type="url"
              placeholder="https://device.tailnet.ts.net"
              readOnly={isUsbMode}
              value={isUsbMode ? USB_ORIGIN : draft.publicOrigin}
              onChange={(event) => {
                if (!isUsbMode) patch({ publicOrigin: event.target.value.trim() });
              }}
            />
          </label>
          {draftOriginValid && (
            <p>
              {t(locale, "webCompanionOpenAfterPair")} <code>{(isUsbMode ? USB_ORIGIN : draft.publicOrigin)}/mobile/</code>
            </p>
          )}
          <div className="g2-actions">
            <button onClick={() => void cancel()}>{t(locale, "evenG2Cancel")}</button>
            <button
              className="g2-primary"
              disabled={busy || !draftOriginValid}
              onClick={() => {
                patch({
                  interfaceName: "",
                  allowBrowser: false,
                  ...(isUsbMode ? { publicOrigin: USB_ORIGIN } : {}),
                });
                setStage("scope");
              }}
            >
              {t(locale, "evenG2ChooseAccess")} <UiIcon name="arrow" />
            </button>
          </div>
        </div>
      )}

      {stage === "transport" && !isBrowserMode && (
        <div className="g2-settings__body">
          <h4>{t(locale, "evenG2ConnectToCanvasTTY")}</h4>
          <span className="g2-tag">
            {t(locale, "evenG2DirectLocalConnection")}
          </span>
          <p className="g2-muted">
            {t(locale, "evenG2CanvasTTYChoosesALocalNetwork")}
          </p>
          <ol>
            <li>{t(locale, "evenG2ConnectYourPhoneAndComputer")}</li>
            <li>{t(locale, "evenG2ChooseThisComputerSAddress")}</li>
            <li>{t(locale, "evenG2EnterTheCodeInThe")}</li>
          </ol>
          <label>
            {t(locale, "evenG2ComputerNetworkAddress")}
            <select
              value={draft.interfaceName}
              onChange={(event) =>
                patch({ interfaceName: event.target.value })
              }
            >
              <option value="">
                {t(locale, "evenG2ChooseANetwork")}
              </option>
              {state.transport.addresses.map((address) => (
                <option key={address.id} value={address.name}>
                  {address.address} · {address.name}
                </option>
              ))}
            </select>
          </label>
          <div className="g2-actions">
            <span className="g2-muted">
              {selected
                ? t(locale, "evenG2AddressAvailable")
                : t(locale, "evenG2ConnectThisComputerToWi")}
            </span>
            <button className="button-with-icon" disabled={busy} onClick={() => void refresh()}>
              <UiIcon name="reload" size="1.2em" />
              {t(locale, "evenG2Refresh")}
            </button>
          </div>
          <p className="g2-muted">
            {t(locale, "evenG2ThisLocalPreviewUsesHTTP")}
          </p>
          <div className="g2-actions">
            <button onClick={() => void cancel()}>
              {t(locale, "evenG2Cancel")}
            </button>
            <button
              className="g2-primary"
              disabled={!selected || busy}
              onClick={() => setStage("scope")}
            >
              {t(locale, "evenG2ChooseAccess")}{" "}
              <UiIcon name="arrow" />
            </button>
          </div>
        </div>
      )}

      {stage === "scope" && (
        <div className="g2-settings__body">
          <h4>{t(locale, "evenG2ChooseTheWorkspaceAndSessions")}</h4>
          <label>
            {t(locale, "evenG2FolderForNewSessions")}
            <div className="g2-path">
              <span>
                {draft.workspace || t(locale, "evenG2NoFolderSelected")}
              </span>
              <button
                onClick={() =>
                  void window.canvasTTY.dialog
                    .pickDirectory(draft.workspace || undefined)
                    .then((path) => {
                      if (path) patch({ workspace: path });
                    })
                }
              >
                <UiIcon name="folder" />
                {t(locale, "evenG2Choose")}
              </button>
            </div>
          </label>
          <div className="g2-session-list">
            {state.availableSessions.length ? (
              state.availableSessions.map((session) => (
                <label key={session.id}>
                  <input
                    type="checkbox"
                    checked={draft.sessionIds.includes(session.id)}
                    onChange={(e) =>
                      patch({
                        sessionIds: e.target.checked
                          ? [...draft.sessionIds, session.id]
                          : draft.sessionIds.filter((id) => id !== session.id),
                      })
                    }
                  />
                  <span>
                    {session.title}
                    <small>{session.provider}</small>
                  </span>
                </label>
              ))
            ) : (
              <p className="g2-muted">
                {t(locale, "evenG2NoSessionsAreOpenYou")}
              </p>
            )}
          </div>
          <div className="g2-permissions">
            {(
              [
                [
                  "allowInput",
                  isBrowserMode
                    ? t(locale, "webCompanionSendTextAndRename")
                    : t(locale, "evenG2SendTextVoiceAndRename"),
                ],
                [
                  "allowCreate",
                  t(locale, "evenG2CreateSessionsInThisFolder"),
                ],
                [
                  "allowClose",
                  t(locale, "evenG2CloseSharedSessions"),
                ],
                ...(!isBrowserMode
                  ? [[
                      "allowBrowser",
                      t(locale, "evenG2OpenTheProjectBrowser"),
                    ]] as const
                  : []),
              ] as const
            ).map(([key, label]) => (
              <label key={key}>
                <input
                  type="checkbox"
                  checked={draft[key]}
                  onChange={(e) => patch({ [key]: e.target.checked })}
                />
                {label}
              </label>
            ))}
          </div>
          {!isBrowserMode && (
            <div className="g2-speech-setup">
              <h4>{t(locale, "evenG2VoiceOnThisMac")}</h4>
              <p>
                {state.speech?.available
                  ? t(locale, "evenG2Ready") + state.speech.model
                  : t(locale, "evenG2PrepareLocalRecognitionOnceAudio")}
              </p>
              {state.speechSetup?.phase === "downloading" ||
              state.speechSetup?.phase === "verifying" ? (
                <>
                  <progress
                    max={state.speechSetup.total}
                    value={state.speechSetup.received}
                    aria-label={t(locale, "evenG2SpeechModelDownload")}
                  />
                  <p>
                    {state.speechSetup.phase === "verifying"
                      ? t(locale, "evenG2VerifyingDownload")
                      : `${Math.round(state.speechSetup.received / 1048576)} / ${Math.round(state.speechSetup.total / 1048576)} МБ`}
                  </p>
                  <button
                    onClick={() =>
                      void command({ type: "cancel-speech-setup" })
                    }
                  >
                    {t(locale, "evenG2CancelDownload")}
                  </button>
                </>
              ) : (
                state.speechSetup?.supported && (
                  <button
                    onClick={() => {
                      preparingSpeech.current = true;
                      void command({ type: "prepare-speech" });
                    }}
                    disabled={busy}
                  >
                    {state.speechSetup.phase === "ready"
                      ? t(locale, "evenG2UseBuiltInNemotron3")
                      : t(locale, "evenG2PrepareNemotron35716")}
                  </button>
                )
              )}
              {state.speechSetup?.phase === "error" && (
                <p role="status">
                  {t(locale, "evenG2TheModelCouldNotBe")}
                </p>
              )}
              <details>
                <summary>
                  {t(locale, "evenG2UseAnExistingSpeechApplication")}
                </summary>
                <label>
                  {t(locale, "evenG2HandyExecutable")}
                  <input
                    value={draft.speechExecutable}
                    onChange={(e) =>
                      patch({ speechExecutable: e.target.value })
                    }
                  />
                </label>
                <label>
                  {t(locale, "evenG2InstalledModelID")}
                  <input
                    value={draft.speechModel}
                    onChange={(e) => patch({ speechModel: e.target.value })}
                  />
                </label>
              </details>
            </div>
          )}
          <p className="g2-muted">
            {t(locale, "evenG2TheseSettingsApplyToPaired")}
          </p>
          <div className="g2-actions">
            <button onClick={() => setStage(isBrowserMode && !editing ? "web" : "overview")}>
              {t(locale, "evenG2Back")}
            </button>
            <button
              className="g2-primary"
              disabled={
                busy ||
                (isBrowserMode && !draftOriginValid) ||
                (!draft.sessionIds.length &&
                  !(draft.allowCreate && draft.workspace))
              }
              onClick={() => void saveAndPair()}
            >
              {editing
                ? t(locale, "evenG2SaveAccess")
                : t(locale, "evenG2EnableAndConnect")}{" "}
              <UiIcon name="arrow" />
            </button>
          </div>
        </div>
      )}

      {stage === "pair" && (
        <div className="g2-settings__body">
          <h4>
            {isBrowserMode ? t(locale, "webCompanionPairTitle") : t(locale, "evenG2OpenCanvasTTYInEvenApp")}
          </h4>
          {isBrowserMode ? (
            <p>
              {t(locale, isUsbMode ? "webCompanionUsbPairOpen" : "webCompanionPairOpen")}{" "}
              <a href={`${state.config.publicOrigin}/mobile/`} target="_blank" rel="noreferrer">
                {state.config.publicOrigin}/mobile/
              </a>
              {t(locale, "webCompanionPairInstructions")}
            </p>
          ) : (
            <p>{t(locale, "evenG2EnterTheseSixDigitsIn")}</p>
          )}
          {!state.transport.ready && (
            <p className="g2-settings__error">
              {isBrowserMode ? t(locale, "webCompanionListenerUnavailable") : t(locale, "evenG2TheSelectedNetworkIsUnavailable")}
            </p>
          )}
          {state.pairing ? (
            <>
              <div className="g2-pair-offer">
                <div>
                  <p className="g2-muted">
                    {t(locale, "evenG2CanvasTTYPairingCode")}
                  </p>
                  <strong className="g2-pair-code">
                    {state.pairing.code}
                  </strong>
                  <p className="g2-muted">
                    {t(locale, "evenG2ValidFor")}{" "}
                    {Math.max(
                      0,
                      Math.ceil(
                        (state.pairing.expiresAt - Date.now()) / 1000,
                      ),
                    )}{" "}
                    {t(locale, "evenG2Seconds")}
                  </p>
                  <button
                    onClick={() =>
                      window.canvasTTY.clipboard.writeText(
                        state.pairing!.code,
                      )
                    }
                  >
                    <UiIcon name="copy" />
                    {t(locale, "evenG2CopyCode")}
                  </button>
                </div>
              </div>
              {state.pairing.pending ? (
                <div className="g2-approval">
                  <strong>{state.pairing.pending.name}</strong>
                  <p>
                    {t(locale, "evenG2ThisAppEnteredTheCorrect")}
                  </p>
                  <div className="g2-actions">
                    <button
                      onClick={() => void command({ type: "reject" })}
                    >
                      {t(locale, "evenG2Reject")}
                    </button>
                    <button
                      className="g2-primary"
                      disabled={busy}
                      onClick={() =>
                        void command({
                          type: "approve",
                          id: state.pairing!.pending!.id,
                        }).then((next) => {
                          if (next) setStage("overview");
                        })
                      }
                    >
                      {t(locale, "evenG2AllowConnection")}
                    </button>
                  </div>
                </div>
              ) : (
                <p className="g2-waiting">
                  {isBrowserMode ? t(locale, "webCompanionWaiting") : t(locale, "evenG2WaitingForConfirmationFromEven")}
                </p>
              )}
            </>
          ) : (
            <button
              className="g2-primary"
              disabled={busy || !state.transport.ready}
              onClick={() => void command({ type: "begin-pairing" })}
            >
              {t(locale, "evenG2CreatePairingCode")}
            </button>
          )}
          <div className="g2-actions">
            <button onClick={() => void cancel()}>
              {t(locale, "evenG2FinishLater")}
            </button>
            {state.pairing && (
              <button
                disabled={busy}
                onClick={() => void command({ type: "begin-pairing" })}
              >
                {t(locale, "evenG2NewCode")}
              </button>
            )}
          </div>
        </div>
      )}
    </section>
  );

  if (stage !== "overview") {
    return (
      <section className={isUsbMode ? "g2-controls g2-controls--embedded" : "g2-controls"} ref={panelRef}>
        {isUsbMode && <p className="g2-section-label">{t(locale, "usbCompanionSection")}</p>}
        {renderWizard()}
      </section>
    );
  }

  if (isUsbMode) {
    return (
      <section className="g2-controls g2-controls--overview g2-controls--embedded" ref={panelRef}>
        <p className="g2-section-label">{t(locale, "usbCompanionSection")}</p>
        <section
          className="g2-settings"
          data-setting-label={t(locale, "webCompanionUsbCardTitle")}
          tabIndex={-1}
          aria-label={t(locale, "webCompanionUsbCardTitle")}
        >
          <header className="g2-settings__heading">
            <span className="g2-settings__icon"><UiIcon name="terminal" size={30} /></span>
            <div>
              <span className="g2-settings__eyebrow">{t(locale, "webCompanionUsbEyebrow")}</span>
              <h3>{t(locale, "webCompanionUsbCardTitle")}</h3>
              <p>{t(locale, "webCompanionUsbCardDescription")}</p>
            </div>
            <span className={"g2-settings__status " + (currentModeOnline ? "is-online" : "")}>
              {statusLabel}
            </span>
          </header>
          {error && (
            <p className="g2-settings__error" role="alert">
              {error}
            </p>
          )}
          <div className={`g2-settings__entry${currentModeActive ? " g2-settings__entry--multi" : ""}`}>
            {currentModeActive ? (
              <>
                <button type="button" onClick={openUsbSetup}>
                  {t(locale, "usbCompanionGuideAction")}
                </button>
                <button
                  className="g2-primary"
                  disabled={busy}
                  onClick={() => void startBrowserConnect()}
                >
                  {t(locale, "webCompanionPairBrowser")} <UiIcon name="arrow" />
                </button>
              </>
            ) : (
              <button type="button" className="g2-primary" onClick={openUsbSetup}>
                {t(locale, "usbCompanionSetupAction")} <UiIcon name="arrow" />
              </button>
            )}
          </div>
          {otherModeEnabled && (
            <p className="g2-settings__notice" role="note">
              {backendMode === "glasses"
                ? t(locale, "usbCompanionSwitchFromG2Hint")
                : t(locale, "usbCompanionSwitchFromWebHint")}
            </p>
          )}
          {currentModeActive && (
            <div className="g2-settings__connections">
              <p className="g2-muted">
                {t(locale, "usbCompanionStatus")}{" "}
                {state.config.enabled ? t(locale, "evenG2Enabled") : t(locale, "evenG2Off")} ·{" "}
                <a href={`${USB_ORIGIN}/mobile/`} target="_blank" rel="noreferrer">
                  {USB_ORIGIN}/mobile/
                </a>
              </p>
              {connectionControls}
            </div>
          )}
        </section>
      </section>
    );
  }

  if (isTailscaleMode) {
    return (
      <section className="g2-controls g2-controls--overview" ref={panelRef}>
        <p className="g2-section-label">{t(locale, "webCompanionSectionStatus")}</p>
        <section
          className="g2-settings"
          data-setting-label={t(locale, "webCompanion")}
          tabIndex={-1}
          aria-label={t(locale, "webCompanion")}
        >
          <header className="g2-settings__heading">
            <span className="g2-settings__icon"><UiIcon name="browser" size={30} /></span>
            <div>
              <span className="g2-settings__eyebrow">{t(locale, "webCompanion").toUpperCase()}</span>
              <h3>{t(locale, "webCompanionTitle")}</h3>
              <p>
                {currentModeActive
                  ? t(locale, "webCompanionSubtitle")
                  : t(locale, "webCompanionOverview")}
              </p>
            </div>
            <span className={"g2-settings__status " + (currentModeOnline ? "is-online" : "")}>
              {statusLabel}
            </span>
          </header>
          {error && (
            <p className="g2-settings__error" role="alert">
              {error}
            </p>
          )}
          {currentModeActive && (
            <div className="g2-settings__entry">
              <button
                className="g2-primary"
                disabled={busy}
                onClick={() => void startBrowserConnect()}
              >
                {t(locale, "webCompanionPairBrowser")} <UiIcon name="arrow" />
              </button>
            </div>
          )}
          {otherModeEnabled && (
            <p className="g2-settings__notice" role="note">
              {backendMode === "usb"
                ? t(locale, "webCompanionSwitchFromUsbHint")
                : t(locale, "webCompanionSwitchFromG2Hint")}
            </p>
          )}
          {currentModeActive && (
            <div className="g2-settings__connections">
              <p className="g2-muted">
                {t(locale, "webCompanionStatus")}{" "}
                {state.config.enabled ? t(locale, "evenG2Enabled") : t(locale, "evenG2Off")} ·{" "}
                <a href={`${state.config.publicOrigin}/mobile/`} target="_blank" rel="noreferrer">
                  {state.config.publicOrigin}/mobile/
                </a>
              </p>
              {connectionControls}
            </div>
          )}
        </section>

        <p className="g2-section-label">{t(locale, "webCompanionSectionRemote")}</p>
        <section
          className="g2-settings"
          data-setting-label={t(locale, "webCompanionTailscaleTitle")}
          tabIndex={-1}
          aria-label={t(locale, "webCompanionTailscaleTitle")}
        >
          <header className="g2-settings__heading">
            <span className="g2-settings__icon"><UiIcon name="browser" size={30} /></span>
            <div>
              <span className="g2-settings__eyebrow">{t(locale, "webCompanionTailscaleEyebrow")}</span>
              <h3>{t(locale, "webCompanionTailscaleTitle")}</h3>
              <p>{t(locale, "webCompanionTailscaleDescription")}</p>
              <p className="g2-settings__hint">
                {t(locale, "webCompanionOriginCurrent")}{" "}
                {currentModeActive ? state.config.publicOrigin : t(locale, "webCompanionOriginNotSet")}
              </p>
            </div>
            {currentModeActive && (
              <span className={"g2-settings__status " + (currentModeEnabled ? "is-online" : "")}>
                {t(locale, "webCompanionActiveBadge")}
              </span>
            )}
          </header>
          <div className="g2-settings__entry">
            <button type="button" onClick={openTailscaleSetup}>
              {t(locale, "webCompanionConfigure")}
            </button>
          </div>
        </section>
      </section>
    );
  }

  const activeLanInterface = state.config.interfaceName || t(locale, "evenG2LocalNetworkAuto");

  return (
    <section className="g2-controls g2-controls--overview" ref={panelRef}>
      <p className="g2-section-label">{t(locale, "evenG2SectionGlasses")}</p>
      <section
        className="g2-settings"
        data-setting-label={t(locale, "devicesTabEvenG2")}
        tabIndex={-1}
        aria-label="Even G2"
      >
        <header className="g2-settings__heading">
          <span className="g2-settings__icon"><GlassesIcon /></span>
          <div>
            <span className="g2-settings__eyebrow">EVEN G2</span>
            <h3>{t(locale, "evenG2YourSessionsOnYourGlasses")}</h3>
            <p>{t(locale, "evenG2ReadResponsesSpeakToAn")}</p>
            {currentModeActive && (
              <p className="g2-settings__hint">{t(locale, "evenG2ConnectOnceChooseWhatYour")}</p>
            )}
          </div>
          <span className={"g2-settings__status " + (currentModeOnline ? "is-online" : "")}>
            {statusLabel}
          </span>
        </header>
        {error && (
          <p className="g2-settings__error" role="alert">
            {error}
          </p>
        )}
        <div className="g2-settings__entry">
          <button
            className="g2-primary"
            disabled={busy}
            onClick={() => void startGlassesConnect()}
          >
            {!currentModeActive ? t(locale, "webCompanionSwitchToG2") : t(locale, "evenG2ConnectEvenG2")}{" "}
            <UiIcon name="arrow" />
          </button>
        </div>
        {!currentModeActive && (
          <p className="g2-settings__notice" role="note">
            {backendMode === "usb"
              ? t(locale, "evenG2SwitchFromUsbDescription")
              : t(locale, "webCompanionSwitchDescription")}
          </p>
        )}
        {currentModeActive && (
          <div className="g2-settings__connections">{connectionControls}</div>
        )}
      </section>

      <p className="g2-section-label">{t(locale, "evenG2SectionNetwork")}</p>
      <section
        className="g2-settings"
        data-setting-label={t(locale, "evenG2LocalNetwork")}
        tabIndex={-1}
        aria-label={t(locale, "evenG2LocalNetwork")}
      >
        <header className="g2-settings__heading">
          <span className="g2-settings__icon"><UiIcon name="sliders-horizontal" size={30} /></span>
          <div>
            <span className="g2-settings__eyebrow">{t(locale, "evenG2LocalNetworkEyebrow")}</span>
            <h3>{t(locale, "evenG2LocalNetwork")}</h3>
            <p>
              {!currentModeActive
                ? t(locale, backendMode === "usb" ? "evenG2LocalNetworkSwitchFromUsbNote" : "evenG2LocalNetworkSwitchNote")
                : t(locale, "evenG2CanvasTTYChoosesALocalNetwork")}
            </p>
            {currentModeActive && (
              <p className="g2-settings__hint">
                {t(locale, "evenG2LocalNetworkActiveInterface")} {activeLanInterface}
                {state.transport.kind === "lan" && state.transport.origin ? ` · ${state.transport.origin}` : ""}
              </p>
            )}
          </div>
        </header>
        <div className="g2-settings__entry">
          <button type="button" onClick={openGlassesNetwork}>
            {t(locale, "evenG2LocalNetworkSettings")}
          </button>
        </div>
      </section>
    </section>
  );
}
