import { useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactElement, type ReactNode, type RefObject } from "react";
import type { LocaleId } from "../../../../shared/contracts";
import { UiIcon } from "../../components/UiIcon";
import { useListboxPopover } from "../../lib/useListboxPopover";

export interface SlidingIndicatorState {
  ready: boolean;
  animated: boolean;
  x: number;
  y: number;
  width: number;
  height: number;
  stretch: "" | "sx1" | "sx2" | "sy1" | "sy2";
}

export function useSlidingIndicator(
  containerRef: RefObject<HTMLElement | null>,
  activeKey: string,
  extraDeps: readonly unknown[] = []
): SlidingIndicatorState {
  const [state, setState] = useState<SlidingIndicatorState>({
    ready: false,
    animated: false,
    x: 0,
    y: 0,
    width: 0,
    height: 0,
    stretch: ""
  });
  const prevRect = useRef<{ x: number; y: number } | null>(null);
  const flipRef = useRef(false);

  useLayoutEffect(() => {
    const container = containerRef.current;
    if (!container) return;

    const measure = (allowAnimation: boolean): void => {
      const activeEl = container.querySelector<HTMLElement>("[data-slide-active='true']");
      if (!activeEl) {
        setState((current) => current.ready ? { ...current, ready: false } : current);
        return;
      }
      const x = activeEl.offsetLeft;
      const y = activeEl.offsetTop;
      const width = activeEl.offsetWidth;
      const height = activeEl.offsetHeight;
      if (width <= 0 || height <= 0) return;

      let stretch: SlidingIndicatorState["stretch"] = "";
      if (allowAnimation && prevRect.current) {
        const dx = Math.abs(x - prevRect.current.x);
        const dy = Math.abs(y - prevRect.current.y);
        if (dx > 2 || dy > 2) {
          flipRef.current = !flipRef.current;
          stretch = dx >= dy
            ? (flipRef.current ? "sx1" : "sx2")
            : (flipRef.current ? "sy1" : "sy2");
        }
      }
      prevRect.current = { x, y };
      setState({
        ready: true,
        animated: allowAnimation && Boolean(stretch),
        x,
        y,
        width,
        height,
        stretch
      });
    };

    measure(prevRect.current !== null);

    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(() => measure(false));
    observer.observe(container);
    return () => observer.disconnect();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [containerRef, activeKey, ...extraDeps]);

  return state;
}

export function SlToggleSwitch({
  checked,
  ariaLabel,
  title,
  disabled = false,
  onChange
}: {
  checked: boolean;
  ariaLabel: string;
  title?: string;
  disabled?: boolean;
  onChange(checked: boolean): void;
}): React.JSX.Element {
  return (
    <span className="sl-toggle__switch sl-toggle__switch--compact" data-checked={String(checked)}>
      <input
        className="sl-toggle__input"
        type="checkbox"
        role="switch"
        checked={checked}
        disabled={disabled}
        aria-label={ariaLabel}
        title={title}
        onChange={(event) => onChange(event.target.checked)}
      />
      <span className="sl-toggle__track" aria-hidden="true">
        <span className="sl-toggle__thumb" />
      </span>
    </span>
  );
}

export function SettingGroup({
  label,
  description,
  layout = "field",
  disclosure,
  children
}: {
  label: string;
  description?: string;
  layout?: "field" | "stacked";
  disclosure?: { expand: string; collapse: string };
  children: ReactNode;
}): React.JSX.Element {
  const [expanded, setExpanded] = useState(false);
  const sectionRef = useRef<HTMLElement | null>(null);

  useEffect(() => {
    const node = sectionRef.current;
    if (!disclosure || !node) return;
    const onExpand = (): void => setExpanded(true);
    node.addEventListener("canvastty:expand-collapsible", onExpand);
    return () => node.removeEventListener("canvastty:expand-collapsible", onExpand);
  }, [disclosure]);

  const copy = (
    <div className="setting-group__copy">
      <h3>{label}</h3>
      {description && <p className="setting-group__description">{description}</p>}
    </div>
  );
  if (disclosure) {
    return (
      <section
        ref={sectionRef}
        data-setting-label={label}
        data-collapsible="true"
        data-expanded={expanded ? "true" : "false"}
        tabIndex={-1}
        className={`setting-group setting-group--field setting-group--stacked setting-group--collapsible${expanded ? " setting-group--open" : ""}`}
      >
        <button
          type="button"
          className="setting-group__summary"
          aria-expanded={expanded}
          onClick={() => setExpanded((current) => !current)}
        >
          {copy}
          <span className="setting-inline-action setting-group__disclosure">
            <span className="setting-group__expand">{disclosure.expand}</span>
            <span className="setting-group__collapse">{disclosure.collapse}</span>
            <span className="setting-group__chevron" aria-hidden="true">
              <UiIcon name="chevron" size="1em" />
            </span>
          </span>
        </button>
        <div className="setting-group__collapse-shell" aria-hidden={!expanded}>
          <div className="setting-group__collapse-inner">
            <div className="setting-group__control">{children}</div>
          </div>
        </div>
      </section>
    );
  }
  return (
    <section data-setting-label={label} tabIndex={-1} className={`setting-group setting-group--field${layout === "stacked" ? " setting-group--stacked" : ""}`}>
      {copy}
      <div className="setting-group__control">{children}</div>
    </section>
  );
}

export function Segmented({
  value,
  options,
  wrap = false,
  disabled = false,
  className = "",
  onChange
}: {
  value: string;
  options: [string, string][];
  wrap?: boolean;
  disabled?: boolean;
  className?: string;
  onChange(value: string): void;
}): React.JSX.Element {
  const containerRef = useRef<HTMLDivElement>(null);
  const indicator = useSlidingIndicator(containerRef, value, [options.length, wrap]);

  return (
    <div
      ref={containerRef}
      className={`segmented${wrap ? " segmented--wrap" : ""}${indicator.ready ? " segmented--sliding" : ""}${className ? ` ${className}` : ""}`}
    >
      {indicator.ready && (
        <span
          className={`segmented__indicator${indicator.animated ? " segmented__indicator--animated" : ""}`}
          aria-hidden="true"
          style={{
            width: `${indicator.width}px`,
            height: `${indicator.height}px`,
            transform: `translate3d(${indicator.x}px, ${indicator.y}px, 0)`
          }}
        >
          <i className={indicator.stretch ? `jelly-${indicator.stretch}` : undefined} />
        </span>
      )}
      {options.map(([optionValue, label]) => {
        const active = value === optionValue;
        return (
          <button
            className={active ? "segmented__button segmented__button--active" : "segmented__button"}
            type="button"
            key={optionValue}
            data-slide-active={active ? "true" : undefined}
            aria-pressed={active}
            disabled={disabled}
            onClick={() => onChange(optionValue)}
          >{label}</button>
        );
      })}
    </div>
  );
}

export function SettingSectionTabs({
  value,
  options,
  ariaLabel,
  onChange
}: {
  value: string;
  options: [string, string][];
  ariaLabel: string;
  onChange(value: string): void;
}): React.JSX.Element {
  return (
    <div className="settings-subtabs" role="group" aria-label={ariaLabel}>
      <Segmented value={value} options={options} onChange={onChange} />
    </div>
  );
}

export function SettingSelect({
  value,
  ariaLabel,
  disabled = false,
  className = "",
  onChange,
  children
}: {
  value: string;
  ariaLabel: string;
  disabled?: boolean;
  className?: string;
  onChange(value: string): void;
  children: ReactNode;
}): React.JSX.Element {
  return (
    <select
      className={`setting-select${className ? ` ${className}` : ""}`}
      aria-label={ariaLabel}
      value={value}
      disabled={disabled}
      onChange={(event) => onChange(event.currentTarget.value)}
    >
      {children}
    </select>
  );
}

/** Options describe values and labels only. The popup renders CanvasTTY buttons. */
export function SettingDropdown<T extends string>({ locale, value, ariaLabel, disabled = false, onChange, children }: {
  locale: LocaleId;
  value: T;
  ariaLabel: string;
  disabled?: boolean;
  onChange(value: T): void;
  children: ReactElement<{ value: T; children: ReactNode; disabled?: boolean; title?: string }, "option">[];
}): React.JSX.Element {
  const { id, open, close, rootProps, triggerProps, menuProps } = useListboxPopover(locale, disabled);
  const selected = children.find(item => item.props.value === value);
  return (
    <div {...rootProps} className={open ? "setting-dropdown setting-dropdown--open" : "setting-dropdown"}>
      <button {...triggerProps} className="setting-dropdown__trigger" aria-label={ariaLabel} aria-describedby={`${id}-value`}>
        <span id={`${id}-value`} className="setting-dropdown__value">{selected?.props.children}</span>
        <span className="setting-dropdown__chevron" aria-hidden="true"><UiIcon name="chevron" size="1em" /></span>
      </button>
      <div {...menuProps} className="setting-dropdown__popover setting-dropdown__list" aria-label={ariaLabel}>
        {children.map(({ props }) => {
          const active = props.value === value;
          return (
            <button key={props.value} type="button" role="option" aria-selected={active} tabIndex={-1} disabled={props.disabled} title={props.title}
              className={active ? "setting-dropdown__option setting-dropdown__option--active" : "setting-dropdown__option"}
              onClick={() => { onChange(props.value); close(true); }}>
              <span>{props.children}</span>
              {active && <UiIcon name="done" size="0.95em" />}
            </button>
          );
        })}
      </div>
    </div>
  );
}

export function SettingFontSelect({
  value,
  fonts,
  defaultLabel,
  fallbackStack,
  searchPlaceholder,
  emptyLabel,
  ariaLabel,
  onChange
}: {
  value: string;
  fonts: string[];
  defaultLabel: string;
  fallbackStack: string;
  searchPlaceholder: string;
  emptyLabel: string;
  ariaLabel: string;
  onChange(value: string): void;
}): React.JSX.Element {
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState("");
  const rootRef = useRef<HTMLDivElement>(null);
  const searchRef = useRef<HTMLInputElement>(null);
  const listRef = useRef<HTMLDivElement>(null);

  const allFonts = useMemo(() => {
    const list = value && !fonts.includes(value) ? [value, ...fonts] : fonts;
    const trimmed = query.trim().toLocaleLowerCase();
    if (!trimmed) return list;
    return list.filter((font) => font.toLocaleLowerCase().includes(trimmed));
  }, [fonts, value, query]);

  useEffect(() => {
    if (!open) {
      setQuery("");
      return;
    }
    const frame = requestAnimationFrame(() => {
      searchRef.current?.focus();
      const active = listRef.current?.querySelector<HTMLElement>("[aria-selected='true']");
      active?.scrollIntoView({ block: "nearest" });
    });
    const onPointerDown = (event: MouseEvent): void => {
      if (rootRef.current && !rootRef.current.contains(event.target as Node)) {
        setOpen(false);
      }
    };
    const onKeyDown = (event: KeyboardEvent): void => {
      if (event.key === "Escape") {
        event.stopPropagation();
        setOpen(false);
      }
    };
    document.addEventListener("mousedown", onPointerDown);
    window.addEventListener("keydown", onKeyDown, true);
    return () => {
      cancelAnimationFrame(frame);
      document.removeEventListener("mousedown", onPointerDown);
      window.removeEventListener("keydown", onKeyDown, true);
    };
  }, [open]);

  const showDefault = !query.trim() || defaultLabel.toLocaleLowerCase().includes(query.trim().toLocaleLowerCase());

  return (
    <div ref={rootRef} className={`setting-dropdown${open ? " setting-dropdown--open" : ""}`}>
      <button
        type="button"
        className="setting-dropdown__trigger"
        aria-label={ariaLabel}
        aria-haspopup="listbox"
        aria-expanded={open}
        onClick={() => setOpen((current) => !current)}
      >
        <span
          className="setting-dropdown__value"
          style={{ fontFamily: value ? `"${value}", ${fallbackStack}` : fallbackStack }}
        >
          {value || defaultLabel}
        </span>
        <span className="setting-dropdown__chevron" aria-hidden="true">
          <UiIcon name="chevron" size="1em" />
        </span>
      </button>
      {open && (
        <div className="setting-dropdown__popover" data-wheel-owner="local">
          <div className="setting-dropdown__search">
            <UiIcon name="search" size="0.9em" />
            <input
              ref={searchRef}
              type="search"
              value={query}
              placeholder={searchPlaceholder}
              aria-label={searchPlaceholder}
              onChange={(event) => setQuery(event.currentTarget.value)}
            />
          </div>
          <div ref={listRef} className="setting-dropdown__list" role="listbox" aria-label={ariaLabel}>
            {showDefault && (
              <button
                type="button"
                role="option"
                aria-selected={value === ""}
                className={value === "" ? "setting-dropdown__option setting-dropdown__option--active" : "setting-dropdown__option"}
                style={{ fontFamily: fallbackStack }}
                onClick={() => { onChange(""); setOpen(false); }}
              >
                <span>{defaultLabel}</span>
                {value === "" && <UiIcon name="done" size="0.95em" />}
              </button>
            )}
            {allFonts.map((font) => {
              const active = value === font;
              return (
                <button
                  key={font}
                  type="button"
                  role="option"
                  aria-selected={active}
                  className={active ? "setting-dropdown__option setting-dropdown__option--active" : "setting-dropdown__option"}
                  style={{ fontFamily: `"${font}", ${fallbackStack}` }}
                  onClick={() => { onChange(font); setOpen(false); }}
                >
                  <span>{font}</span>
                  {active && <UiIcon name="done" size="0.95em" />}
                </button>
              );
            })}
            {!showDefault && allFonts.length === 0 && (
              <p className="setting-dropdown__empty">{emptyLabel}</p>
            )}
          </div>
        </div>
      )}
    </div>
  );
}

export function SettingSlider({
  value,
  min,
  max,
  step = 1,
  ariaLabel,
  output,
  disabled = false,
  onChange
}: {
  value: number;
  min: number;
  max: number;
  step?: number;
  ariaLabel?: string;
  output: string;
  disabled?: boolean;
  onChange(value: number): void;
}): React.JSX.Element {
  return (
    <label className="ui-scale-setting">
      <input
        type="range"
        min={min}
        max={max}
        step={step}
        aria-label={ariaLabel}
        disabled={disabled}
        value={value}
        onChange={(event) => onChange(Number(event.currentTarget.value))}
      />
      <output>{output}</output>
    </label>
  );
}
