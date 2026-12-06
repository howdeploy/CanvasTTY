import { useEffect, useId, useRef, useState, type CSSProperties } from "react";
import type { LocaleId, SessionSnapshot } from "../../../../shared/contracts";
import { UiIcon } from "../../components/UiIcon";
import { t } from "../../lib/i18n";
import { failureClipboardText, failureSummary, type FailureSummary } from "./failureSummary";
import { CanvasHudPanel } from "../workspace/CanvasHudPanel";
import { focusHudElement, ownerHudSlot } from "../workspace/browserHudFocus";

const FAILURE_TOOLTIP_GAP = 6;
const FAILURE_TOOLTIP_MARGIN = 16;
const FAILURE_TOOLTIP_MAX_WIDTH = 520;
const FAILURE_TOOLTIP_MAX_DETAILS_HEIGHT = 260;
const FAILURE_TOOLTIP_MIN_DETAILS_HEIGHT = 80;
/** Header, summary lines, the diagnostics toggle and paddings above the scrollable raw output. */
const FAILURE_TOOLTIP_CHROME_HEIGHT = 132;
const FAILURE_TOOLTIP_CLOSE_DELAY_MS = 160;
const FAILURE_COPIED_FEEDBACK_MS = 1_500;

/** What a failed session shows: the derived summary plus the raw diagnostics to keep secondary. */
export type SessionFailure = FailureSummary;

interface SessionFailureDetailsProps {
  details: SessionFailure;
  locale: LocaleId;
}

interface CanvasFailurePlacement {
  root: HTMLElement;
  left: number;
  top: number | undefined;
  bottom: number | undefined;
  width: number;
  height: number;
  detailsHeight: number;
}

let activeCanvasFailure: { id: string; close(): void } | null = null;

function sameCanvasFailurePlacement(previous: CanvasFailurePlacement | null, next: CanvasFailurePlacement): boolean {
  return previous?.root === next.root && previous.left === next.left && previous.top === next.top
    && previous.bottom === next.bottom && previous.width === next.width && previous.height === next.height
    && previous.detailsHeight === next.detailsHeight;
}

function positionCanvasFailure(trigger: HTMLButtonElement): CanvasFailurePlacement | null {
  const slot = ownerHudSlot(trigger);
  if (trigger.ownerDocument !== document && !slot) return null;
  const root = (slot ?? trigger).closest(".workspace")?.querySelector<HTMLElement>(":scope > .canvas-overlays");
  if (!root) return null;

  const area = root.getBoundingClientRect();
  const bounds = trigger.getBoundingClientRect();
  const list = trigger.closest(".usage-list")?.getBoundingClientRect();
  if (list && (bounds.bottom <= list.top || bounds.top >= list.bottom)) return null;
  const origin = slot?.getBoundingClientRect();
  const top = bounds.top + (origin?.top ?? 0) - area.top;
  const bottom = bounds.bottom + (origin?.top ?? 0) - area.top;
  const left = bounds.left + (origin?.left ?? 0) - area.left;
  const right = bounds.right + (origin?.left ?? 0) - area.left;
  const width = Math.min(FAILURE_TOOLTIP_MAX_WIDTH, area.width - FAILURE_TOOLTIP_MARGIN * 2);
  if (width <= 0 || bottom <= 0 || top >= area.height || right <= 0 || left >= area.width) return null;
  const availableBelow = area.height - bottom - FAILURE_TOOLTIP_GAP - FAILURE_TOOLTIP_MARGIN;
  const availableAbove = top - FAILURE_TOOLTIP_GAP - FAILURE_TOOLTIP_MARGIN;
  const placeBelow = availableBelow >= availableAbove;
  const height = Math.min(area.height - 2 * FAILURE_TOOLTIP_MARGIN, placeBelow ? availableBelow : availableAbove);
  if (height <= 0) return null;
  return {
    root,
    left: Math.max(FAILURE_TOOLTIP_MARGIN, Math.min(right - width, area.width - width - FAILURE_TOOLTIP_MARGIN)),
    top: placeBelow ? Math.max(FAILURE_TOOLTIP_MARGIN, bottom + FAILURE_TOOLTIP_GAP) : undefined,
    bottom: placeBelow ? undefined : Math.max(FAILURE_TOOLTIP_MARGIN, area.height - top + FAILURE_TOOLTIP_GAP),
    width,
    height,
    detailsHeight: Math.max(FAILURE_TOOLTIP_MIN_DETAILS_HEIGHT,
      Math.min(FAILURE_TOOLTIP_MAX_DETAILS_HEIGHT, height - FAILURE_TOOLTIP_CHROME_HEIGHT))
  };
}

/**
 * Failure summary a failed session can show; null for every other status. The raw
 * diagnostics fall back to an explicit "no output" note so the collapsed section
 * never pretends the terminal said something it did not.
 */
export function sessionFailureDetails(session: SessionSnapshot, locale: LocaleId): SessionFailure | null {
  const summary = failureSummary(session, locale);
  if (!summary) return null;
  return {
    ...summary,
    diagnostics: summary.diagnostics ?? session.failureDetails ?? `${t(locale, "failureOutputUnavailable")}${session.exitCode ?? "unknown"}`
  };
}

export function SessionFailureDetails({ details: failure, locale }: SessionFailureDetailsProps): React.JSX.Element {
  const triggerRef = useRef<HTMLButtonElement>(null);
  const tooltipRef = useRef<HTMLDivElement>(null);
  const closeTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const copiedTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const [open, setOpen] = useState(false);
  const [copied, setCopied] = useState(false);
  const [canvasPlacement, setCanvasPlacement] = useState<CanvasFailurePlacement | null>(null);
  const restoringFocus = useRef(false);
  const instanceId = useId();
  const details = failureClipboardText(failure);

  const cancelClose = (): void => {
    if (closeTimer.current === null) return;
    clearTimeout(closeTimer.current);
    closeTimer.current = null;
  };

  const closeTooltip = (): void => {
    cancelClose();
    if (activeCanvasFailure?.id === instanceId) activeCanvasFailure = null;
    setOpen(false);
  };

  const scheduleClose = (): void => {
    cancelClose();
    closeTimer.current = setTimeout(closeTooltip, FAILURE_TOOLTIP_CLOSE_DELAY_MS);
  };

  const positionTooltip = (): boolean => {
    const trigger = triggerRef.current;
    if (!trigger) return false;
    const next = positionCanvasFailure(trigger);
    if (!next) return false;
    setCanvasPlacement((previous) => sameCanvasFailurePlacement(previous, next) ? previous : next);
    return true;
  };

  const openTooltip = (): void => {
    cancelClose();
    if (restoringFocus.current || !positionTooltip()) return;
    if (activeCanvasFailure?.id !== instanceId) activeCanvasFailure?.close();
    activeCanvasFailure = { id: instanceId, close: closeTooltip };
    setOpen(true);
  };

  const focusCanvasTrigger = (): void => {
    const trigger = triggerRef.current;
    if (!trigger) return;
    cancelClose();
    restoringFocus.current = true;
    void focusHudElement(trigger).finally(() => {
      restoringFocus.current = false;
    });
  };

  const closeAndRefocus = (): void => {
    closeTooltip();
    focusCanvasTrigger();
  };

  const handleEscape = (event: React.KeyboardEvent<HTMLElement>): void => {
    if (event.key !== "Escape") return;
    event.preventDefault();
    event.stopPropagation();
    closeAndRefocus();
  };

  const handleTriggerKeyDown = (event: React.KeyboardEvent<HTMLButtonElement>): void => {
    if (open && event.key === "Tab" && !event.shiftKey) {
      const first = tooltipRef.current?.querySelector<HTMLElement>("button");
      if (first) {
        event.preventDefault();
        event.stopPropagation();
        cancelClose();
        void focusHudElement(first);
        return;
      }
    }
    handleEscape(event);
  };

  const handleTooltipKeyDown = (event: React.KeyboardEvent<HTMLDivElement>): void => {
    if (event.key === "Tab" && event.shiftKey
      && event.currentTarget.querySelector("button") === event.target) {
      event.preventDefault();
      event.stopPropagation();
      focusCanvasTrigger();
      return;
    }
    handleEscape(event);
  };

  const copyDetails = (): void => {
    window.canvasTTY.clipboard.writeText(details);
    setCopied(true);
    if (copiedTimer.current !== null) clearTimeout(copiedTimer.current);
    copiedTimer.current = setTimeout(() => setCopied(false), FAILURE_COPIED_FEEDBACK_MS);
  };

  useEffect(() => {
    const trigger = triggerRef.current;
    if (!open || !trigger) return;
    const reposition = (): void => {
      if (!positionTooltip()) closeTooltip();
    };
    const scene = trigger.closest(".workspace__scene");
    const camera = scene ? new MutationObserver(reposition) : null;
    if (scene) camera?.observe(scene, { attributes: true, attributeFilter: ["style"] });
    window.addEventListener("resize", reposition);
    window.addEventListener("scroll", reposition, true);
    window.addEventListener("canvastty:hud-layout", reposition);
    return () => {
      camera?.disconnect();
      window.removeEventListener("canvastty:hud-layout", reposition);
      window.removeEventListener("resize", reposition);
      window.removeEventListener("scroll", reposition, true);
    };
  }, [open]);

  useEffect(() => () => {
    cancelClose();
    if (activeCanvasFailure?.id === instanceId) activeCanvasFailure = null;
    if (copiedTimer.current !== null) clearTimeout(copiedTimer.current);
  }, []);

  const tooltipContents = (
    <>
      <header className="usage-row__failure-header">
        <strong className="usage-row__failure-headline">{failure.headline}</strong>
        <div className="usage-row__failure-actions">
          <button
            className="usage-row__failure-copy"
            type="button"
            onClick={copyDetails}
            title={copied ? t(locale, "copiedErrorDetails") : t(locale, "copyErrorDetails")}
            aria-label={copied ? t(locale, "copiedErrorDetails") : t(locale, "copyErrorDetails")}
          >
            {copied ? <UiIcon name="done" size={16} /> : <UiIcon name="copy" size={16} />}
          </button>
          <button
            className="usage-row__failure-close"
            type="button"
            onClick={closeAndRefocus}
            title={t(locale, "closeErrorDetails")}
            aria-label={t(locale, "closeErrorDetails")}
          >
            <UiIcon name="close" size={16} />
          </button>
        </div>
      </header>
      <p className="usage-row__failure-summary">
        <span className="usage-row__failure-detail">{failure.detail}</span>
        {failure.possibleCause && <code className="usage-row__failure-cause">{failure.possibleCause}</code>}
      </p>
      {failure.diagnostics && (
        <details className="usage-row__failure-diagnostics">
          <summary>
            <span>{t(locale, "failureDiagnostics")}</span>
            <small>{t(locale, "failureDiagnosticsHint")}</small>
          </summary>
          <pre className="usage-row__failure-details" tabIndex={0}>{failure.diagnostics}</pre>
        </details>
      )}
    </>
  );
  const tooltipProps = {
    ref: tooltipRef,
    role: "group",
    "aria-label": t(locale, "statusFailed"),
    onMouseEnter: cancelClose,
    onMouseLeave: scheduleClose,
    onFocus: cancelClose,
    onBlur: scheduleClose,
    onKeyDown: handleTooltipKeyDown
  };

  return (
    <>
      <button
        ref={triggerRef}
        className="usage-row__failure-trigger"
        type="button"
        aria-expanded={open}
        title={t(locale, "showErrorDetails")}
        aria-label={t(locale, "showErrorDetails")}
        onClick={openTooltip}
        onMouseEnter={openTooltip}
        onMouseLeave={scheduleClose}
        onFocus={openTooltip}
        onBlur={scheduleClose}
        onKeyDown={handleTriggerKeyDown}
      >
        <UiIcon name="error" size={24} />
      </button>
      {open && canvasPlacement && (
        <CanvasHudPanel id="attention-details" placement={canvasPlacement.root} style={{
          position: "absolute",
          left: canvasPlacement.left,
          top: canvasPlacement.top,
          bottom: canvasPlacement.bottom,
          zIndex: 1
        }}>
          <div
            {...tooltipProps}
            className="usage-row__failure-tooltip"
            data-canvas-hud="true"
            data-interactive="true"
            data-canvas-wheel-priority="local"
            style={{
              "--failure-tooltip-width": `${canvasPlacement.width}px`,
              "--failure-tooltip-max-height": `${canvasPlacement.height}px`,
              "--failure-tooltip-details-max-height": `${canvasPlacement.detailsHeight}px`
            } as CSSProperties}
          >
            {tooltipContents}
          </div>
        </CanvasHudPanel>
      )}
    </>
  );
}
