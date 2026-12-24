import { useCallback, useEffect, useId, useRef, useState } from "react";
import type { LocaleId } from "../../../shared/contracts";

/** Keep an app-styled listbox above scrolling panels and inside the owning dialog's focus scope. */
export function useListboxPopover(locale: LocaleId, disabled: boolean) {
  const id = useId();
  const triggerRef = useRef<HTMLButtonElement>(null);
  const menuRef = useRef<HTMLDivElement>(null);
  const lookup = useRef({ prefix: "", at: 0 });
  const [open, setOpen] = useState(false);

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
    const desiredHeight = Math.min(320, menu.scrollHeight || 320);
    const placeBelow = below >= desiredHeight || below >= above;
    Object.assign(menu.style, {
      width: `${width}px`,
      left: `${Math.max(margin, Math.min(rect.left, window.innerWidth - width - margin))}px`,
      top: placeBelow ? `${rect.bottom + gap}px` : "auto",
      bottom: placeBelow ? "auto" : `${window.innerHeight - rect.top + gap}px`,
      maxHeight: `${Math.max(0, Math.min(320, placeBelow ? below : above))}px`
    });
  }, []);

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
    // Scroll only the popup, keeping the surrounding dialog in place.
    const item = option.getBoundingClientRect(), bounds = menu.getBoundingClientRect();
    if (item.top < bounds.top + 6) menu.scrollTop -= bounds.top + 6 - item.top;
    else if (item.bottom > bounds.bottom - 6) menu.scrollTop += item.bottom - bounds.bottom + 6;
  };

  const focusSelected = (): void => {
    focusOption(menuRef.current?.querySelector<HTMLButtonElement>('[aria-selected="true"]:enabled')
      ?? menuRef.current?.querySelector<HTMLButtonElement>('[role="option"]:enabled') ?? undefined);
  };

  const keyDown = (event: React.KeyboardEvent): void => {
    if (event.key === "Escape" && open) {
      event.preventDefault();
      event.stopPropagation();
      close(true);
    } else if (event.key === "Tab" && open) {
      // Continue tabbing from the trigger after the popup closes.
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
      const options = [...(menuRef.current?.querySelectorAll<HTMLButtonElement>('[role="option"]:enabled') ?? [])];
      if (!options.length) return;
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
      const options = [...(menuRef.current?.querySelectorAll<HTMLButtonElement>('[role="option"]:enabled') ?? [])];
      const current = options.indexOf(document.activeElement as HTMLButtonElement);
      for (let offset = cycle ? 1 : 0; offset < options.length + (cycle ? 1 : 0); offset++) {
        const option = options[(Math.max(0, current) + offset) % options.length];
        const label = option.querySelector("strong")?.textContent ?? option.textContent;
        if (label?.toLocaleLowerCase(locale).startsWith(prefix)) {
          focusOption(option);
          break;
        }
      }
    }
  };

  const onToggle = (event: React.ToggleEvent<HTMLDivElement>): void => {
    const nextOpen = event.newState === "open";
    setOpen(nextOpen);
    if (nextOpen) {
      positionMenu();
      if (!event.currentTarget.contains(document.activeElement)) focusSelected();
    } else lookup.current = { prefix: "", at: 0 };
  };

  return {
    id, open, close,
    rootProps: { "data-shortcut-capture": "true", onKeyDown: keyDown },
    triggerProps: {
      ref: triggerRef, type: "button", disabled, popoverTarget: `${id}-menu`,
      "aria-haspopup": "listbox", "aria-expanded": open, "aria-controls": `${id}-menu`, onClick: positionMenu
    },
    menuProps: {
      ref: menuRef, id: `${id}-menu`, popover: "auto", role: "listbox", "data-wheel-owner": "local", onToggle
    }
  } as const;
}
