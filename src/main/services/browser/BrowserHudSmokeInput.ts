import { spawn } from "node:child_process";
import { createRequire } from "node:module";
import { join } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { app, type BrowserWindow } from "electron";

type Point = { x: number; y: number };
type Key = "a" | "Tab" | "Enter" | "Escape" | "Alt" | "Control" | "Shift";
type Input =
  | { type: "move" | "down" | "up"; point: Point }
  | { type: "wheel"; point: Point; value: number }
  | { type: "key" | "keyDown" | "keyUp"; key: Key };

export function createBrowserHudSmokeInput(owner: BrowserWindow, macModule: string | undefined) {
  const handle = owner.getNativeWindowHandle();
  const zoomed = (point: Point): Point => {
    const zoom = owner.webContents.getZoomFactor();
    return { x: point.x * zoom, y: point.y * zoom };
  };
  const macKeys: Record<Key, number> = { a: 0, Tab: 48, Enter: 36, Escape: 53, Alt: 58, Control: 59, Shift: 56 };
  const mac = process.platform === "darwin" && macModule
    ? createRequire(import.meta.url)(macModule) as {
      releaseHeld(): void;
      send(handle: Buffer, type: string, x: number, y: number, value: number, modifiers: number): bigint | undefined;
    } : undefined;
  const route = async (events: Input[]): Promise<void> => {
    if (!owner.isFocused()) throw new Error("Focus is outside the isolated HUD smoke window");
    if (mac) {
      let flags = 0;
      const send = (type: string, point: Point, value: number): void => {
        mac.send(handle, type, point.x, point.y, value, flags);
      };
      try {
        for (const event of events) {
          if ("key" in event) {
            const key = macKeys[event.key];
            const flag = event.key === "Alt" ? 1 : event.key === "Control" ? 2 : event.key === "Shift" ? 8 : 0;
            if (event.type !== "keyUp") {
              flags |= flag;
              send("keyDown", { x: 0, y: 0 }, key);
            }
            if (event.type !== "keyDown") {
              flags &= ~flag;
              send("keyUp", { x: 0, y: 0 }, key);
            }
          } else {
            const point = zoomed(event.point);
            if (event.type === "down") flags |= 4;
            if (event.type === "up") flags &= ~4;
            if (event.type === "wheel") send("move", point, 0);
            send(event.type, point, "value" in event ? event.value : 0);
          }
          await delay(25);
        }
      } finally {
        mac.releaseHeld();
      }
      return;
    }
    const library = join(app.getAppPath(), "scripts", "lib");
    const [program, args] = process.platform === "win32"
      ? ["powershell.exe", ["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File", join(library, "browser-hud-input-windows.ps1")]]
      : ["python3", [join(library, "browser-hud-input-x11.py")]];
    const serialized = events.map((event) => "point" in event ? { ...event, ...zoomed(event.point) } : event);
    const id = handle.length >= 8 ? handle.readBigUInt64LE() : BigInt(handle.readUInt32LE());
    const [width, height] = owner.getContentSize();
    await runHelper(program, args, JSON.stringify([id.toString(), width, height, serialized]));
  };
  return {
    route,
    hit: mac ? (point: Point): bigint | undefined => {
      const { x, y } = zoomed(point);
      return mac.send(handle, "hit", x, y, 0, 0);
    } : undefined
  };
}

function runHelper(program: string, args: string[], input: string): Promise<void> {
  return new Promise((resolve, reject) => {
    const child = spawn(program, args, { windowsHide: true, stdio: ["pipe", "ignore", "pipe"] });
    let timedOut = false;
    let forceKill: ReturnType<typeof setTimeout> | undefined;
    const timeout = setTimeout(() => {
      timedOut = true;
      // X11 releases held input and flushes it before exiting on SIGTERM.
      child.kill("SIGTERM");
      forceKill = setTimeout(() => child.kill("SIGKILL"), 1000);
    }, 7000);
    let errors = "";
    child.stderr.on("data", (chunk: Buffer) => { errors = (errors + chunk.toString()).slice(-2048); });
    child.stdin.on("error", () => { /* process failure is reported on close */ });
    child.once("error", (error) => {
      clearTimeout(timeout);
      reject(error);
    });
    child.once("close", (code, signal) => {
      clearTimeout(timeout);
      clearTimeout(forceKill);
      if (timedOut) {
        const detail = signal ? ` (terminated by ${signal}, input cleanup unconfirmed)` : "";
        reject(new Error("Isolated HUD input helper timed out" + detail));
      } else if (code === 0) resolve();
      else reject(new Error(errors.trim() || `HUD input helper exited with code ${code}`));
    });
    child.stdin.end(input);
  });
}
