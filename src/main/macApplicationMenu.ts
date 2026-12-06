import type { Menu, MenuItemConstructorOptions, MessageBoxOptions } from "electron";
import type { LocaleId } from "../shared/contracts.ts";

// Electron assigns CmdOrCtrl+W to the close role even when no accelerator is specified.
function windowCloseItem(label: string): MenuItemConstructorOptions {
  return { label, click: (_item, window) => window?.close() };
}

export function startupMenuTemplate(menu: Menu): MenuItemConstructorOptions[] {
  return menu.items.map(({ label, role, submenu }) => {
    const parent = { label, role, submenu: submenu ?? undefined };
    if (!submenu?.items.some(item => item.role === "close")) return parent;
    return {
      ...parent,
      submenu: submenu.items.map(item => item.role === "close"
        ? windowCloseItem(item.label)
        : { role: item.role, type: item.type, label: item.label })
    };
  });
}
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
    { role: "fileMenu", submenu: [windowCloseItem("Close Window")] },
    { role: "editMenu" },
    { role: "viewMenu" },
    { role: "windowMenu" },
    { role: "help", submenu: [] }
  ];
}
