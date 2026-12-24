import { app, type BrowserWindow, type NativeImage, type Rectangle, type WebContents } from "electron";
import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { OPEN_ANI_SIZE, parseOpenAniCommand } from "../../../shared/openAniOs";
import { OpenAniInput } from "./input";

const surface = { x: 0, y: 0, ...OPEN_ANI_SIZE };

// Built-in host plugin. It only owns a new, explicitly launched instance.
// No third-party plugin is granted the ability to read a main window.
export function configureOpenAniOs(): OpenAniOs | undefined {
  if (!process.argv.includes("--openani-os")) return;
  if (process.env.CANVASTTY_OPENANI_OS !== "1" || process.stdin.isTTY || process.stdout.isTTY) {
    app.exit(64);
    return;
  }
  delete process.env.CANVASTTY_OPENANI_OS;
  Reflect.deleteProperty(process.env, "ELECTRON_RENDERER_URL");
  const dir = join(app.getPath("appData"), "OpenANImates", "CanvasTTY");
  mkdirSync(dir, { recursive: true, mode: 0o700 });
  process.env.CANVASTTY_USER_DATA_DIR = dir;
  app.setPath("sessionData", dir);
  app.commandLine.appendSwitch("force-device-scale-factor", "1");
  if (process.platform === "linux") app.disableHardwareAcceleration();
  process.stdout.write("OA-OS 1\n");
  return new OpenAniOs();
}

class OpenAniOs {
  readonly size = OPEN_ANI_SIZE;
  private web?: WebContents;
  private input?: OpenAniInput;
  private running = false;
  private busy = false;
  private first = true;
  private full = true;
  private rate = 24;
  private closed = false;

  attach(window: BrowserWindow): void {
    const web = window.webContents;
    if (process.platform !== "darwin") window.removeMenu();
    this.web = web;
    this.input = new OpenAniInput(web);
    web.setFrameRate(this.rate);
    web.setIgnoreMenuShortcuts(true);
    web.on("paint", (_, dirty, image) => this.paint(dirty, image));
    web.on("did-finish-load", () => {
      this.full = true;
      void this.input?.focus().catch(() => this.fail("input"));
    });
    web.on("render-process-gone", () => { this.full = true; });
    process.stdout.on("error", () => this.shutdown());
    app.once("before-quit", () => { this.closed = true; });
    void this.commands().catch(() => this.fail("protocol"));
  }

  ready(): void {
    if (!this.web || this.closed || this.web.isDestroyed()) return;
    this.running = true;
    this.web.startPainting();
    this.web.invalidate();
    setTimeout(() => {
      if (!this.first || !this.web || this.closed || this.web.isDestroyed()) return;
      void this.web.capturePage(undefined, { stayHidden: true }).then(image => {
        if (this.first) this.paint(surface, image);
      }).catch(() => this.fail("frame"));
    }, 850).unref();
  }

  fail(code: "startup" | "input" | "protocol" | "frame" | "busy"): void {
    if (!this.closed) process.stdout.write("OA-ERROR " + code + "\n");
    this.shutdown();
  }

  private shutdown(): void {
    if (this.closed) return;
    this.closed = true;
    app.quit(); // Normal before-quit persists the isolated workspace and releases its PTYs.
  }

  private paint(dirty: Rectangle, image: NativeImage): void {
    if (!this.running || this.closed || (!this.first && !this.rate) || image.isEmpty()) return;
    // At most one bitmap in flight. If a patch is skipped, resynchronise with
    // a full frame rather than composing a later patch on an outdated base.
    if (this.busy) { this.full = true; return; }
    const size = image.getSize();
    const resized = size.width !== surface.width || size.height !== surface.height;
    const patch = !this.full && !resized && dirty.x >= 0 && dirty.y >= 0 && dirty.width > 0 && dirty.height > 0
      && dirty.x + dirty.width <= surface.width && dirty.y + dirty.height <= surface.height
      && dirty.width * dirty.height < surface.width * surface.height / 2;
    const area = patch ? dirty : surface;
    const bitmap = resized ? image.resize(this.size) : patch ? image.crop(area) : image;
    const pixels = bitmap.toBitmap({ scaleFactor: 1 });
    if (pixels.length !== area.width * area.height * 4) { this.fail("frame"); return; }
    this.first = false;
    this.full = false;
    this.busy = true;
    process.stdout.write(`OA-FRAME ${area.x} ${area.y} ${area.width} ${area.height}\n`);
    process.stdout.write(pixels, () => {
      this.busy = false;
      if (this.closed || !this.web || this.web.isDestroyed()) return;
      if (!this.rate) this.web.stopPainting();
      else if (this.full) this.web.invalidate();
    });
  }

  private async commands(): Promise<void> {
    let pending = "";
    process.stdin.setEncoding("utf8");
    for await (const chunk of process.stdin) {
      if (this.closed || !this.web || this.web.isDestroyed()) return;
      const lines = (pending + chunk).split("\n");
      pending = lines.pop()!;
      if (pending.length > 65536) throw new Error("OpenANI input exceeded its limit");
      for (const line of lines) {
        if (this.closed || this.web.isDestroyed()) return;
        const command = parseOpenAniCommand(line);
        if (command.op === "rate") {
          this.rate = command.fps;
          if (!this.rate) {
            if (!this.first) this.web.stopPainting();
          } else {
            this.full = true;
            this.web.setFrameRate(this.rate);
            this.web.startPainting();
            this.web.invalidate();
          }
        } else if (command.op === "paste") {
          // A real paste event goes through the terminal's encodePasteText path.
          if (this.running && this.rate) this.web.paste();
        } else if (this.running) {
          try { await this.input!.deliver(command.events); }
          catch { this.fail("input"); return; }
        }
      }
    }
    this.shutdown();
  }
}
