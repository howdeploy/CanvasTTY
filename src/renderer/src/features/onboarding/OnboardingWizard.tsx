import { useEffect, useRef, useState } from "react";
import type {
  AgentCliAvailability,
  AppSettings,
  CanvasColorId,
  LocaleId,
  PaletteId
} from "../../../../shared/contracts";
import { isDefaultLaunchProfile, LAUNCH_PROFILES } from "../../../../shared/autoMode";
import { ProviderIcon } from "../../components/ProviderIcon";
import { UiIcon } from "../../components/UiIcon";
import { t, type TranslationKey } from "../../lib/i18n";
import { PROFILE_LABELS } from "../../lib/launchProfiles";
import {
  AGENT_PROVIDERS,
  PROVIDERS,
  resolveHomeLauncherProviders,
  setHomeLauncherProviderEnabled
} from "../../lib/providers";
import { useModalFocus } from "../../lib/useModalFocus";
import { useModalPresence } from "../../lib/useModalPresence";
import { setCanvasLauncherItemEnabled } from "../launcher/canvasLauncher";
import { canvasColorPatch } from "../settings/appearanceSettings";
import { Segmented, SlToggleSwitch } from "../settings/SettingsControls";

interface OnboardingWizardProps {
  open: boolean;
  settings: AppSettings;
  rawSettings: AppSettings;
  agentAvailability: AgentCliAvailability | null;
  onRecheckAgentClis(): Promise<void>;
  onChange(patch: Partial<AppSettings>): Promise<void>;
  onComplete(): void;
  onPresenceChange?(present: boolean): void;
}

interface ThemePreset {
  id: string;
  labelKey: TranslationKey;
  palette: PaletteId;
  canvasColor: CanvasColorId;
  swatches: [string, string, string];
}

const THEME_PRESETS: readonly ThemePreset[] = [
  { id: "sage", labelKey: "onboardingThemeClassic", palette: "sage", canvasColor: "sage", swatches: ["#AAA7A2", "#B8CF99", "#242A27"] },
  { id: "lilac", labelKey: "onboardingThemeLilac", palette: "lilac", canvasColor: "lilac", swatches: ["#B8ADB9", "#D5A2C9", "#292431"] },
  { id: "night", labelKey: "onboardingThemeNight", palette: "night", canvasColor: "night", swatches: ["#222632", "#7EB8DA", "#161922"] },
  { id: "slate", labelKey: "onboardingThemeSlate", palette: "night", canvasColor: "slate", swatches: ["#262B36", "#B8CF99", "#1B1F27"] }
];

const TOTAL_STEPS = 4;

export function OnboardingWizard({
  open,
  settings,
  rawSettings,
  agentAvailability,
  onRecheckAgentClis,
  onChange,
  onComplete,
  onPresenceChange
}: OnboardingWizardProps): React.JSX.Element | null {
  const locale = settings.locale;
  const backdropRef = useRef<HTMLDivElement>(null);
  const dialogRef = useRef<HTMLElement>(null);
  const [present, setPresent] = useState(false);
  const [step, setStep] = useState(0);
  const [checkingClis, setCheckingClis] = useState(false);

  useModalPresence(open, () => [backdropRef.current, dialogRef.current], (visible) => {
    setPresent(visible);
    onPresenceChange?.(visible);
  });

  const modalActive = open || present;
  useModalFocus(dialogRef, modalActive);

  useEffect(() => {
    if (open) setStep(0);
  }, [open]);

  if (!modalActive) return null;

  const homeLauncherProviders = resolveHomeLauncherProviders(settings);

  const finish = (): void => {
    void onChange({ onboardingCompleted: true });
    onComplete();
  };

  const recheckClis = async (): Promise<void> => {
    setCheckingClis(true);
    try {
      await onRecheckAgentClis();
    } finally {
      setCheckingClis(false);
    }
  };

  const stepLabel = t(locale, "onboardingStepLabel")
    .replace("{current}", String(step + 1))
    .replace("{total}", String(TOTAL_STEPS));

  return (
    <div
      ref={backdropRef}
      className={`dialog-backdrop onboarding-backdrop${open ? " onboarding-backdrop--open" : ""}`}
      data-interactive="true"
      onMouseDown={(event) => {
        if (event.target === event.currentTarget) finish();
      }}
    >
      <section
        ref={dialogRef}
        className={`onboarding-dialog${open ? " onboarding-dialog--open" : ""}`}
        role="dialog"
        aria-modal="true"
        aria-labelledby="onboarding-title"
        tabIndex={-1}
        onKeyDown={(event) => {
          if (event.key === "Escape") {
            event.preventDefault();
            finish();
          }
        }}
      >
        <header className="onboarding-dialog__header">
          <div className="onboarding-dialog__meta">
            <span className="onboarding-dialog__badge">{t(locale, "onboardingWelcomeBadge")}</span>
            <span className="onboarding-dialog__step">{stepLabel}</span>
          </div>
          <button
            type="button"
            className="onboarding-dialog__skip"
            onClick={finish}
          >
            {t(locale, "onboardingSkip")}
          </button>
        </header>

        <div className="onboarding-dialog__progress" style={{ gridTemplateColumns: `repeat(${TOTAL_STEPS}, 1fr)` }} aria-hidden="true">
          {Array.from({ length: TOTAL_STEPS }, (_, index) => (
            <span
              key={index}
              className={`onboarding-dialog__dot${index === step ? " onboarding-dialog__dot--active" : index < step ? " onboarding-dialog__dot--done" : ""}`}
            />
          ))}
        </div>

        <div className="onboarding-dialog__body">
          {step === 0 && (
            <>
              <h2 id="onboarding-title">{t(locale, "onboardingStep1Title")}</h2>

              <div className="onboarding-section">
                <span className="onboarding-section__label">{t(locale, "language")}</span>
                <Segmented
                  value={settings.locale}
                  options={[["ru", "Русский"], ["en", "English"]]}
                  onChange={(value) => void onChange({ locale: value as LocaleId })}
                />
              </div>

              <div className="onboarding-section">
                <span className="onboarding-section__label">{t(locale, "palette")}</span>
                <div className="onboarding-themes">
                  {THEME_PRESETS.map((preset) => {
                    const active = settings.palette === preset.palette && settings.canvasColor === preset.canvasColor && settings.canvasBackground === "none";
                    return (
                      <button
                        key={preset.id}
                        type="button"
                        className={`onboarding-theme-card${active ? " onboarding-theme-card--active" : ""}`}
                        aria-pressed={active}
                        onClick={() => void onChange({
                          palette: preset.palette,
                          ...canvasColorPatch(preset.canvasColor),
                          canvasBackground: "none"
                        })}
                      >
                        <span className="onboarding-theme-card__preview" aria-hidden="true">
                          <i style={{ background: preset.swatches[0] }} />
                          <i style={{ background: preset.swatches[1] }} />
                          <i style={{ background: preset.swatches[2] }} />
                        </span>
                        <strong>{t(locale, preset.labelKey)}</strong>
                      </button>
                    );
                  })}
                </div>
              </div>
            </>
          )}

          {step === 1 && (
            <>
              <h2 id="onboarding-title">{t(locale, "onboardingStep2Title")}</h2>

              <div className="onboarding-agents-toolbar">
                <span className="onboarding-section__label">{t(locale, "homeLauncherAgents")}</span>
                <button
                  type="button"
                  className="setting-inline-action"
                  disabled={checkingClis}
                  onClick={() => void recheckClis()}
                >
                  {t(locale, checkingClis ? "agentCliRechecking" : "agentCliRecheck")}
                </button>
              </div>

              <div className="onboarding-agents-list">
                {AGENT_PROVIDERS.map((provider) => {
                  const available = agentAvailability?.[provider] === true;
                  const enabled = available && homeLauncherProviders.includes(provider);
                  return (
                    <div
                      key={provider}
                      className={`onboarding-agent-row${available ? "" : " onboarding-agent-row--missing"}`}
                    >
                      <span className="onboarding-agent-row__identity">
                        <ProviderIcon provider={provider} size="small" />
                        <span>
                          <strong>{PROVIDERS[provider].label}</strong>
                          <small>{t(locale, available ? "onboardingAgentFound" : "onboardingAgentMissing")}</small>
                        </span>
                      </span>
                      <SlToggleSwitch
                        checked={enabled}
                        disabled={!available}
                        ariaLabel={PROVIDERS[provider].label}
                        onChange={(next) => void onChange({
                          homeLauncherProviders: setHomeLauncherProviderEnabled(
                            rawSettings.homeLauncherProviders,
                            provider,
                            next
                          ),
                          canvasLauncherItems: setCanvasLauncherItemEnabled(
                            rawSettings.canvasLauncherItems,
                            provider,
                            next
                          )
                        })}
                      />
                    </div>
                  );
                })}
              </div>
            </>
          )}

          {step === 2 && (
            <>
              <h2 id="onboarding-title">{t(locale, "defaultLaunchProfile")}</h2>

              <div className="onboarding-section">
                <Segmented
                  value={settings.defaultLaunchProfile ?? "auto"}
                  wrap
                  options={LAUNCH_PROFILES.filter(isDefaultLaunchProfile).map((profile) => [profile, t(locale, PROFILE_LABELS[profile])] as [string, string])}
                  onChange={(value) => void onChange({ defaultLaunchProfile: value as AppSettings["defaultLaunchProfile"] })}
                />
              </div>
            </>
          )}

          {step === 3 && (
            <>
              <h2 id="onboarding-title">{t(locale, "onboardingStep3Title")}</h2>

              <div className="onboarding-nav-choices">
                <button
                  type="button"
                  className={`onboarding-nav-card${settings.useScrollWheelToZoom ? " onboarding-nav-card--active" : ""}`}
                  aria-pressed={settings.useScrollWheelToZoom}
                  onClick={() => void onChange({ useScrollWheelToZoom: true })}
                >
                  <strong>{t(locale, "onboardingNavMouseTitle")}</strong>
                  <p>{t(locale, "onboardingNavMouseDesc")}</p>
                </button>
                <button
                  type="button"
                  className={`onboarding-nav-card${!settings.useScrollWheelToZoom ? " onboarding-nav-card--active" : ""}`}
                  aria-pressed={!settings.useScrollWheelToZoom}
                  onClick={() => void onChange({ useScrollWheelToZoom: false })}
                >
                  <strong>{t(locale, "onboardingNavTrackpadTitle")}</strong>
                  <p>{t(locale, "onboardingNavTrackpadDesc")}</p>
                </button>
              </div>

              <div className="onboarding-tips">
                <div className="onboarding-tip">
                  <span className="onboarding-tip__icon"><UiIcon name="home" size="1.1em" /></span>
                  <div>
                    <strong>{t(locale, "onboardingTipMoveTitle")}</strong>
                    <p>{t(locale, "onboardingTipMoveDesc")}</p>
                  </div>
                </div>
                <div className="onboarding-tip">
                  <span className="onboarding-tip__icon"><UiIcon name="terminal" size="1.1em" /></span>
                  <div>
                    <strong>{t(locale, "onboardingTipMenuTitle")}</strong>
                    <p>{t(locale, "onboardingTipMenuDesc")}</p>
                  </div>
                </div>
              </div>
            </>
          )}
        </div>

        <footer className="onboarding-dialog__footer">
          {step > 0 ? (
            <button
              type="button"
              className="onboarding-btn onboarding-btn--secondary"
              onClick={() => setStep((current) => Math.max(0, current - 1))}
            >
              {t(locale, "onboardingBack")}
            </button>
          ) : (
            <span />
          )}
          {step < TOTAL_STEPS - 1 ? (
            <button
              type="button"
              className="onboarding-btn onboarding-btn--primary"
              onClick={() => setStep((current) => Math.min(TOTAL_STEPS - 1, current + 1))}
            >
              {t(locale, "onboardingNext")}
            </button>
          ) : (
            <button
              type="button"
              className="onboarding-btn onboarding-btn--primary"
              onClick={finish}
            >
              {t(locale, "onboardingFinish")}
            </button>
          )}
        </footer>
      </section>
    </div>
  );
}
