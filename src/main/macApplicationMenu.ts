import type { Menu, MenuItemConstructorOptions } from "electron";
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

export function macApplicationMenuTemplate(appName: string, locale: LocaleId,
  onCheckUpdates: () => void): MenuItemConstructorOptions[] {
  return [
    {
      label: appName,
      submenu: [
        { role: "about" },
        { label: locale === "ru" ? "Проверить обновления…" : "Check for Updates…", click: onCheckUpdates },
        { type: "separator" },
        { role: "services" },
        { type: "separator" },
        { role: "hide" },
        { role: "hideOthers" },
        { role: "unhide" },
        { type: "separator" },
        { role: "quit" }
      ]
    },
    { role: "fileMenu", submenu: [windowCloseItem("Close Window")] },
    { role: "editMenu" },
    { role: "viewMenu" },
    { role: "windowMenu" },
    { role: "help", submenu: [] }
  ];
}
