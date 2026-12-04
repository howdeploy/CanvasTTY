import { execFile } from "node:child_process";
import { promisify } from "node:util";

const execFileAsync = promisify(execFile);

let cachedFonts: string[] | null = null;

function parseLines(stdout: string, splitComma = false): string[] {
  const seen = new Set<string>();
  for (const rawLine of stdout.split(/\r?\n/u)) {
    const parts = splitComma ? rawLine.split(",") : [rawLine];
    for (const part of parts) {
      const name = part.trim().replace(/^['"]|['"]$/gu, "");
      if (name.length > 0 && name.length <= 120) seen.add(name);
    }
  }
  return [...seen].sort((a, b) => a.localeCompare(b, undefined, { sensitivity: "base" }));
}

export async function listSystemFonts(): Promise<string[]> {
  if (cachedFonts) return cachedFonts;
  try {
    if (process.platform === "win32") {
      const { stdout } = await execFileAsync(
        "powershell.exe",
        [
          "-NoProfile",
          "-NonInteractive",
          "-Command",
          "Add-Type -AssemblyName System.Drawing; (New-Object System.Drawing.Text.InstalledFontCollection).Families | ForEach-Object { $_.Name }"
        ],
        { timeout: 5000, maxBuffer: 2 * 1024 * 1024 }
      );
      cachedFonts = parseLines(stdout);
      return cachedFonts;
    }

    if (process.platform === "darwin") {
      try {
        const { stdout } = await execFileAsync(
          "fc-list",
          [":", "family"],
          { timeout: 4000, maxBuffer: 2 * 1024 * 1024 }
        );
        const list = parseLines(stdout, true);
        if (list.length > 0) {
          cachedFonts = list;
          return cachedFonts;
        }
      } catch {
        // Fallback to system_profiler below when fontconfig is absent on macOS.
      }
      const { stdout } = await execFileAsync(
        "system_profiler",
        ["SPFontsDataType", "-json"],
        { timeout: 6000, maxBuffer: 8 * 1024 * 1024 }
      );
      const parsed = JSON.parse(stdout) as { SPFontsDataType?: Array<{ typefaces?: Array<{ family?: string }> }> };
      const seen = new Set<string>();
      for (const item of parsed.SPFontsDataType ?? []) {
        for (const face of item.typefaces ?? []) {
          const family = face.family?.trim();
          if (family) seen.add(family);
        }
      }
      cachedFonts = [...seen].sort((a, b) => a.localeCompare(b, undefined, { sensitivity: "base" }));
      return cachedFonts;
    }

    const { stdout } = await execFileAsync(
      "fc-list",
      [":", "family"],
      { timeout: 4000, maxBuffer: 2 * 1024 * 1024 }
    );
    cachedFonts = parseLines(stdout, true);
    return cachedFonts;
  } catch {
    return [];
  }
}
