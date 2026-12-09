import { useEffect, useRef } from "react";
import type { AppSettings, SessionMetadata } from "../../../shared/contracts";
import { displayShortcutBinding } from "../lib/shortcuts";
import { UiIcon } from "./UiIcon";
import { t, type TranslationKey } from "../lib/i18n";

export function ShortcutReference({ settings, editor, onClose }: {
  settings: AppSettings;
  editor: SessionMetadata["nativeEditor"];
  onClose(): void;
}): React.JSX.Element {
  const dialog = useRef<HTMLDialogElement>(null);
  const { locale, shortcuts: bindings } = settings;
  const mac = window.canvasTTY.window.isMacOS;
  const display = (binding: string) => displayShortcutBinding(binding, mac) || t(locale, "disabled");
  const groups: { title: TranslationKey; shortcuts: [string[], TranslationKey][] }[] = [
    { title: "keyboardCanvas", shortcuts: [
      [[bindings.home], "homeShortcut"],
      [[bindings.renameWindow], "renameWindow"],
      [[bindings.closeWindow], "closeWindow"],
      [[bindings.toggleFullscreen], "toggleFullscreen"],
      [[bindings.commandPalette], "commandPalette"],
      [[bindings.openSettings], "settings"],
      [[bindings.toggleDetail], "keyboardToggleDetail"],
      [[bindings.momEntered], "keyboardHideBackgrounds"],
      [[bindings.disableDesign], "keyboardDisableDesign"],
      [[t(locale, "shortcutShiftDrag")], "marqueeSelectionHint"]
    ] },
    { title: "keyboardNavigation", shortcuts: [
      [[bindings.focusUp], "keyboardFocusUp"],
      [[bindings.focusDown], "keyboardFocusDown"],
      [[bindings.focusLeft], "keyboardFocusLeft"],
      [[bindings.focusRight], "keyboardFocusRight"],
      [[settings.canvasWheelCaptureMode === "key" ? settings.canvasWheelOverride ?? ""
        : t(locale, settings.canvasWheelCaptureMode === "always" ? "on" : "off")], "canvasWheelOverrideHint"],
      [[settings.canvasNavigationOverride ?? ""], "canvasNavigationOverrideHint"],
      [["↑ ↓ ← →"], "shortcutMinimapNavigation"]
    ] },
    { title: "keyboardTerminal", shortcuts: [
      [[bindings.terminalCopy], "shortcutCopySelection"],
      [[bindings.terminalPaste], "shortcutPaste"],
      [[bindings.terminalSearch], "terminalSearch"],
      [[bindings.terminalRestart], "shortcutRestartExited"],
      [[bindings.terminalPageUp, bindings.terminalPageDown], "shortcutScrollPages"],
      [["Enter", "Shift+Enter"], "shortcutSearchMatches"]
    ] }
  ];
  if (editor) {
    const shortcuts: [string[], TranslationKey][] = [
      [[editor.submit], "keyboardSubmit"],
      [[editor.submitAlternate], "keyboardSubmitAlternate"],
      [[editor.submitSuper], "keyboardSubmitSuper"],
      [[editor.newline], "shortcutLineBreak"]
    ];
    if (editor.selectAll) shortcuts.push([[editor.selectAll], "keyboardSelectAll"]);
    groups.push({ title: "keyboardCodex", shortcuts });
  }
  const contexts: [string[], TranslationKey][] = [
    [["↑ ↓", "Enter"], "shortcutPaletteNavigation"],
    [["↑ ↓ ← →", "Enter", "Space"], "shortcutRadialNavigation"],
    [["Enter", "Escape"], "shortcutRenameConfirm"],
    [["Escape"], "shortcutDismiss"]
  ];
  const rows = (shortcuts: [string[], TranslationKey][]): React.JSX.Element => (
    <dl className="shortcut-reference">
      {shortcuts.map(([keys, label]) => (
        <div key={label}>
          <dt>{t(locale, label)}</dt>
          <dd>{keys.map((key, index) => <kbd key={index} data-disabled={!key}>{display(key)}</kbd>)}</dd>
        </div>
      ))}
    </dl>
  );
  const preset = settings.keyboardPreset === "custom" ? t(locale, "keyboardCustom")
    : ({ macos: "macOS", windows: "Windows", linux: "Linux" })[settings.keyboardPreset];

  useEffect(() => {
    const element = dialog.current;
    element?.showModal();
    return () => element?.close();
  }, []);

  return (
    <dialog ref={dialog} className="shortcut-reference-dialog" aria-labelledby="shortcut-reference-title"
      data-interactive="true" data-canvas-wheel-priority="local"
      onCancel={(event) => { event.preventDefault(); onClose(); }}
      onMouseDown={(event) => { if (event.target === event.currentTarget) onClose(); }}>
      <div className="shortcut-reference-dialog__panel">
        <header className="shortcut-reference-dialog__header">
          <div>
            <h2 id="shortcut-reference-title">{t(locale, "keyboardShortcuts")}</h2>
            <p>{t(locale, "keyboardPreset")}: <strong>{preset}</strong></p>
          </div>
          <button type="button" autoFocus onClick={onClose} aria-label={t(locale, "close")}>
            <UiIcon name="close" size={18} />
          </button>
        </header>
        <div className="shortcut-reference-dialog__columns">
          {groups.map((group) => (
            <section key={group.title}>
              <h3>{t(locale, group.title)}</h3>
              {rows(group.shortcuts)}
              {group.title === "keyboardCodex" && <p className="shortcut-reference-dialog__note">
                {t(locale, "keyboardCodexDescription")}
              </p>}
            </section>
          ))}
        </div>
        <section className="shortcut-reference-dialog__contexts">
          <h3>{t(locale, "keyboardContexts")}</h3>
          {rows(contexts)}
        </section>
      </div>
    </dialog>
  );
}
