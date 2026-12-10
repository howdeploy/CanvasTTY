import { useCallback, useEffect, useId, useRef, useState } from "react";
import type { LocaleId } from "../../../../shared/contracts";
import { UiIcon } from "../../components/UiIcon";
import { t } from "../../lib/i18n";

/** A launcher field with an app-rendered, top-layer account menu. */
export function AccountProfilePicker({ profiles, value, disabled, unavailableReason, selectedName, locale, onChange }: {
  profiles: readonly { id: string; name: string; description: string }[];
  selectedName?: string;
  value: string;
  disabled: boolean;
  unavailableReason?: string;
  locale: LocaleId;
  onChange(value: string): void;
}): React.JSX.Element {
  const id = useId();
  const triggerRef = useRef<HTMLButtonElement>(null);
  const menuRef = useRef<HTMLDivElement>(null);
  const lookup = useRef({ prefix: "", at: 0 });
  const [open, setOpen] = useState(false);
  const selected = profiles.find(profile => profile.id === value);

  const positionMenu = useCallback(() => {
    const trigger = triggerRef.current, menu = menuRef.current;
    if (!trigger || !menu) return;
    const rect = trigger.getBoundingClientRect();
    const margin = 12, gap = 8;
    const topEdge = (parseFloat(getComputedStyle(trigger).getPropertyValue("--titlebar-height")) || 0) + margin;
    if (rect.bottom <= topEdge || rect.top >= window.innerHeight - margin) {
      menu.hidePopover();
      return;
    }
    const width = Math.min(rect.width, window.innerWidth - margin * 2);
    const below = window.innerHeight - rect.bottom - margin - gap;
    const above = rect.top - topEdge - gap;
    const placeBelow = below >= Math.min(320, (profiles.length + 1) * 64 + 12) || below >= above;
    Object.assign(menu.style, {
      width: `${width}px`,
      left: `${Math.max(margin, Math.min(rect.left, window.innerWidth - width - margin))}px`,
      top: placeBelow ? `${rect.bottom + gap}px` : "auto",
      bottom: placeBelow ? "auto" : `${window.innerHeight - rect.top + gap}px`,
      maxHeight: `${Math.max(0, Math.min(320, placeBelow ? below : above))}px`
    });
  }, [profiles.length]);

  const close = (restoreFocus = false): void => {
    menuRef.current?.hidePopover();
    setOpen(false);
    lookup.current = { prefix: "", at: 0 };
    if (restoreFocus) triggerRef.current?.focus();
  };

  useEffect(() => {
    if (disabled) menuRef.current?.hidePopover();
  }, [disabled]);

  useEffect(() => {
    if (!open) return;
    const onScroll = (event: Event): void => {
      if (!menuRef.current?.contains(event.target as Node)) positionMenu();
    };
    window.addEventListener("resize", positionMenu);
    document.addEventListener("scroll", onScroll, true);
    return () => {
      window.removeEventListener("resize", positionMenu);
      document.removeEventListener("scroll", onScroll, true);
    };
  }, [open, positionMenu]);

  const focusOption = (option?: HTMLButtonElement): void => {
    const menu = menuRef.current;
    if (!option || !menu) return;
    option.focus({ preventScroll: true });
    // Keep keyboard navigation inside this list without moving the launcher.
    const item = option.getBoundingClientRect(), bounds = menu.getBoundingClientRect();
    if (item.top < bounds.top + 6) menu.scrollTop -= bounds.top + 6 - item.top;
    else if (item.bottom > bounds.bottom - 6) menu.scrollTop += item.bottom - bounds.bottom + 6;
  };

  const focusSelected = (): void => {
    focusOption(menuRef.current?.querySelector<HTMLButtonElement>('[aria-selected="true"]') ?? undefined);
  };

  const keyDown = (event: React.KeyboardEvent): void => {
    if (event.key === "Escape" && open) {
      event.preventDefault();
      event.stopPropagation();
      close(true);
    } else if (event.key === "Tab" && open) {
      // Continue tabbing from the field, rather than a disappearing menu option.
      close(true);
    } else if (["ArrowDown", "ArrowUp", "Home", "End"].includes(event.key)) {
      event.preventDefault();
      lookup.current = { prefix: "", at: 0 };
      if (!open) {
        positionMenu();
        menuRef.current?.showPopover();
        focusSelected();
        return;
      }
      const options = [...(menuRef.current?.querySelectorAll<HTMLButtonElement>('[role="option"]') ?? [])];
      const current = options.indexOf(document.activeElement as HTMLButtonElement);
      const next = event.key === "Home" ? 0 : event.key === "End" ? options.length - 1
        : (current + (event.key === "ArrowDown" ? 1 : -1) + options.length) % options.length;
      focusOption(options[next]);
    } else if (event.key.length === 1 && !event.ctrlKey && !event.altKey && !event.metaKey
      && (event.key !== " " || Date.now() - lookup.current.at < 750 && lookup.current.prefix)) {
      event.preventDefault();
      const now = Date.now();
      const previous = now - lookup.current.at < 750 ? lookup.current.prefix : "";
      const key = event.key.toLocaleLowerCase(locale);
      const cycle = !previous || previous === key;
      const prefix = cycle ? key : previous + key;
      lookup.current = { prefix, at: now };
      if (!open) { positionMenu(); menuRef.current?.showPopover(); }
      const options = [...(menuRef.current?.querySelectorAll<HTMLButtonElement>('[role="option"]') ?? [])];
      const current = options.indexOf(document.activeElement as HTMLButtonElement);
      for (let offset = cycle ? 1 : 0; offset < options.length + (cycle ? 1 : 0); offset++) {
        const option = options[(Math.max(0, current) + offset) % options.length];
        if (option.querySelector("strong")?.textContent?.toLocaleLowerCase(locale).startsWith(prefix)) {
          focusOption(option);
          break;
        }
      }
    }
  };

  const choose = (next: string): void => { onChange(next); close(true); };
  const option = (optionValue: string, name: string, description: string): React.JSX.Element => (
    <button key={optionValue} type="button" role="option" className="launch-account-profile__option"
      aria-selected={value === optionValue} tabIndex={-1} data-account-id={optionValue}
      onClick={() => choose(optionValue)}>
      <span className="launch-account-profile__option-copy">
        <strong>{name}</strong>
        <small title={description}>{description}</small>
      </span>
      {value === optionValue && <UiIcon name="done" size={18} />}
    </button>
  );

  return (
    <div className="launch-account-profile" data-shortcut-capture="true" onKeyDown={keyDown}>
      <button ref={triggerRef} type="button" className="launch-account-profile__trigger" disabled={disabled}
        popoverTarget={`${id}-menu`} aria-haspopup="listbox" aria-expanded={open} aria-controls={`${id}-menu`}
        aria-labelledby={`${id}-label ${id}-value`} aria-describedby={unavailableReason ? `${id}-hint` : undefined}
        onClick={positionMenu}>
        <span className="launch-account-profile__copy">
          <small id={`${id}-label`}>{t(locale, "accountProfileChoose")}</small>
          <strong id={`${id}-value`} title={selectedName ?? selected?.name}>{selectedName ?? selected?.name ?? t(locale, "accountProfileDefault")}</strong>
        </span>
        <span className="launch-account-profile__chevron" aria-hidden="true"><UiIcon name="chevron" size={20} /></span>
      </button>
      <div ref={menuRef} id={`${id}-menu`} popover="auto" role="listbox" aria-labelledby={`${id}-label`}
        className="launch-account-profile__menu" data-wheel-owner="local"
        onToggle={event => {
          const nextOpen = event.newState === "open";
          setOpen(nextOpen);
          if (nextOpen) {
            positionMenu();
            if (!event.currentTarget.contains(document.activeElement)) focusSelected();
          } else lookup.current = { prefix: "", at: 0 };
        }}>
        {option("", t(locale, "accountProfileDefault"), t(locale, "accountProfileBinaryDefault"))}
        {profiles.map(profile => option(profile.id, profile.name, profile.description))}
      </div>
      {unavailableReason && <small id={`${id}-hint`} className="launch-account-profile__hint">{unavailableReason}</small>}
    </div>
  );
}
