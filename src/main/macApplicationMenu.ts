import type { Menu, MenuItemConstructorOptions, MessageBoxOptions } from "electron";
import type { LocaleId } from "../shared/contracts.ts";

// Electron assigns CmdOrCtrl+W to the close role even when no accelerator is specified.
function windowCloseItem(label: string): MenuItemConstructorOptions {
  return { label, click: (_item, window) => window?.close() };
}

export function startupMenuTemplate(menu: Menu, requestQuit?: () => Promise<void>): MenuItemConstructorOptions[] {
  return menu.items.map(({ label, role, submenu }) => {
    const parent = { label, role, submenu: submenu ?? undefined };
    if (!submenu?.items.some(item => item.role === "close" || (requestQuit && item.role === "quit"))) return parent;
    return {
      ...parent,
      submenu: submenu.items.map(item => item.role === "quit" && requestQuit
        ? { label: item.label, accelerator: "Command+Q", click: requestQuit }
        : item.role === "close"
        ? windowCloseItem(item.label)
        : { role: item.role, type: item.type, label: item.label })
    };
  });
}

export function createQuitConfirmation(appName: string,
  showDialog: (options: MessageBoxOptions) => Promise<{ response: number }>,
  quit: () => void): (locale: LocaleId) => Promise<void> {
  let confirming = false;
  let accepted = false;
  return async (locale) => {
    const russian = locale === "ru";
    const quitLabel = russian ? "Выйти" : "Quit";
    if (confirming || accepted) return;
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
      if (response === 1) {
        accepted = true;
        quit();
      }
    } catch (error) {
      console.error("Could not confirm quit:", error);
    } finally {
      confirming = false;
    }
  };
}

export function macApplicationMenuTemplate(appName: string, locale: LocaleId,
  onCheckUpdates: () => void,
  requestQuit: (locale: LocaleId) => Promise<void>): MenuItemConstructorOptions[] {
  const russian = locale === "ru";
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
          click: () => requestQuit(locale)
        }
      ]
    },
    { role: "fileMenu", submenu: [windowCloseItem("Close Window")] },
    { role: "editMenu" },
    { role: "viewMenu" },
    { role: "windowMenu" },
    { role: "help", submenu: [] }
  ];
}
