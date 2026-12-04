import type { BrowserTabAction } from "./contracts.ts";

interface ShortcutInput {
  code: string;
  meta: boolean;
  control: boolean;
  shift: boolean;
  alt: boolean;
}

export function browserTabShortcut(input: ShortcutInput, mac: boolean): BrowserTabAction | null {
  if (input.alt || input.meta !== mac || input.control === mac) return null;
  if (input.code === "KeyW" && !input.shift) return "close";
  if (input.code === "KeyT") return input.shift ? "reopen" : "new";
  return null;
}
