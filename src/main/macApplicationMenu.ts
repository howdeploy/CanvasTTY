import type { MenuItemConstructorOptions, MessageBoxOptions } from "electron";
import type { LocaleId } from "../shared/contracts.ts";

// Changing the language rebuilds the menu while a confirmation may still be open.
let confirming = false;

export function macApplicationMenuTemplate(appName: string, locale: LocaleId,
  onCheckUpdates: () => void,
  showDialog: (options: MessageBoxOptions) => Promise<{ response: number }>,
  quit: () => void): MenuItemConstructorOptions[] {
  const russian = locale === "ru";
  const quitLabel = russian ? "Выйти" : "Quit";
  async function requestQuit(): Promise<void> {
    if (confirming) return;
    confirming = true;
    try {
      const { response } = await showDialog({
        type: "question",
        message: russian ? `Выйти из ${appName}?` : `Quit ${appName}?`,
        detail: russian
          ? "Активные сеансы терминала будут завершены."
          : "Active terminal sessions will end.",
        buttons: [russian ? "Отмена" : "Cancel", quitLabel],
        defaultId: 0,
        cancelId: 0
      });
      if (response === 1) quit();
    } catch (error) {
      console.error("Could not confirm quit:", error);
    } finally {
      confirming = false;
    }
  }

  return [
    {
      label: appName,
      submenu: [
        { role: "about" },
        { label: russian ? "Проверить обновления…" : "Check for Updates…", click: onCheckUpdates },
        { type: "separator" },
        { role: "services" },
        { type: "separator" },
        { role: "hide" },
        { role: "hideOthers" },
        { role: "unhide" },
        { type: "separator" },
        {
          label: russian ? `Выйти из ${appName}…` : `Quit ${appName}…`,
          accelerator: "Command+Q",
          click: requestQuit
        }
      ]
    },
    { role: "fileMenu" },
    { role: "editMenu" },
    { role: "viewMenu" },
    { role: "windowMenu" },
    { role: "help", submenu: [] }
  ];
}
