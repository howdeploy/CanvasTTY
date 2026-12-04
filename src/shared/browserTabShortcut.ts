import type { BrowserTabAction } from "./contracts.ts";

interface ShortcutInput {
  code: string;
  meta: boolean;
  control: boolean;
  shift: boolean;
  alt: boolean;
}

export function browserTabShortcut(input: ShortcutInput, mac: boolean): BrowserTabAction | null {
  const { code, meta, control, shift, alt } = input;
  if (code === "Tab" && control && !meta && !alt) return shift ? "previous" : "next";
  const historyModifier = mac ? meta && !alt : alt && !meta;
  if (historyModifier && !control && !shift) {
    if (code === "ArrowLeft") return "back";
    if (code === "ArrowRight") return "forward";
  }
  const primaryModifier = mac ? meta && !control : control && !meta;
  if (!primaryModifier || alt) return null;
  if (code === "KeyW" && !shift) return "close";
  if (code === "KeyT") return shift ? "reopen" : "new";
  return null;
}
