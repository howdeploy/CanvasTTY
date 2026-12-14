import type { WebContents } from "electron";
import type { DuoSurfaceInput } from "../../../shared/duoSurface";
import { OPEN_ANI_SIZE } from "../../../shared/openAniOs";

const special: Record<string, number> = {
  Backspace: 8, Tab: 9, Enter: 13, Shift: 16, Control: 17, Alt: 18, Escape: 27,
  " ": 32, PageUp: 33, PageDown: 34, End: 35, Home: 36, ArrowLeft: 37, ArrowUp: 38,
  ArrowRight: 39, ArrowDown: 40, Insert: 45, Delete: 46, Meta: 91,
  ";": 186, "=": 187, ",": 188, "-": 189, ".": 190, "/": 191, "`": 192,
  "[": 219, "\\": 220, "]": 221, "'": 222
};
const buttons = { left: 1, right: 2, middle: 4 } as const;

function keyInfo(key: string) {
  const virtual = Object.hasOwn(special, key) ? special[key]
    : /^F\d+$/.test(key) ? 111 + Number(key.slice(1)) : key.toUpperCase().charCodeAt(0);
  const code = /^[a-z]$/i.test(key) ? "Key" + key.toUpperCase()
    : /^\d$/.test(key) ? "Digit" + key : key === " " ? "Space" : key;
  return { key, code, windowsVirtualKeyCode: virtual, nativeVirtualKeyCode: virtual };
}

// Only this WebContents receives input, even while the game owns native focus.
// There is no debugger port or client-provided method.
export class OpenAniInput {
  private keys = new Set<string>();
  private down = 0;
  private x = 0;
  private y = 0;

  constructor(
    private readonly web: WebContents,
    private readonly size: () => { width: number; height: number } = () => OPEN_ANI_SIZE
  ) {}

  async focus(): Promise<void> {
    if (!this.web.debugger.isAttached()) this.web.debugger.attach();
    await this.web.debugger.sendCommand("Emulation.setFocusEmulationEnabled", { enabled: true });
  }

  async release(): Promise<void> {
    for (const [button, bit] of Object.entries(buttons)) {
      if (!(this.down & bit)) continue;
      this.down &= ~bit;
      await this.web.debugger.sendCommand("Input.dispatchMouseEvent", {
        type: "mouseReleased", button, buttons: this.down, x: this.x, y: this.y, clickCount: 1
      });
    }
    for (const key of this.keys) {
      await this.web.debugger.sendCommand("Input.dispatchKeyEvent", { type: "keyUp", ...keyInfo(key) });
    }
    this.keys.clear();
  }

  async detach(): Promise<void> {
    if (this.web.isDestroyed() || !this.web.debugger.isAttached()) return;
    try { await this.release(); }
    catch { this.down = 0; this.keys.clear(); }
    if (!this.web.isDestroyed() && this.web.debugger.isAttached()) this.web.debugger.detach();
  }

  async deliver(events: DuoSurfaceInput[], active: () => boolean = () => true): Promise<void> {
    if (!active()) return;
    if (!this.web.debugger.isAttached()) await this.focus();
    for (const e of events) {
      if (!active()) return;
      if (e.type === "release") { await this.release(); continue; }
      if (e.type === "text") {
        await this.web.debugger.sendCommand("Input.insertText", { text: e.text });
        continue;
      }
      const m = e.modifiers ?? [];
      const modifiers = (m.includes("alt") ? 1 : 0) | (m.includes("control") ? 2 : 0)
        | (m.includes("meta") ? 4 : 0) | (m.includes("shift") ? 8 : 0);
      if ("key" in e) {
        const pressed = e.type === "keyDown";
        const text = pressed && !(modifiers & 7) ? (e.key === "Enter" ? "\r" : e.key === " " ? " " : "") : "";
        const autoRepeat = pressed && this.keys.has(e.key);
        if (pressed) this.keys.add(e.key);
        else this.keys.delete(e.key);
        await this.web.debugger.sendCommand("Input.dispatchKeyEvent", {
          type: e.type, ...keyInfo(e.key), text, autoRepeat, modifiers
        });
        continue;
      }
      const zoom = this.web.getZoomFactor();
      const { width, height } = this.size();
      this.x = e.x * (width - 1) / zoom;
      this.y = e.y * (height - 1) / zoom;
      const at = { x: this.x, y: this.y, modifiers };
      if (e.type === "mouseWheel") {
        await this.web.debugger.sendCommand("Input.dispatchMouseEvent", {
          type: "mouseWheel", ...at, deltaX: e.deltaX, deltaY: e.deltaY
        });
        continue;
      }
      const button = e.button ?? "left";
      if (e.type === "mouseDown") this.down |= buttons[button];
      if (e.type === "mouseUp") this.down &= ~buttons[button];
      const move = e.type === "mouseMove";
      await this.web.debugger.sendCommand("Input.dispatchMouseEvent", {
        type: move ? "mouseMoved" : e.type === "mouseDown" ? "mousePressed" : "mouseReleased",
        ...at, button: move && !this.down ? "none" : button, buttons: this.down,
        clickCount: move ? 0 : e.clickCount ?? 1
      });
    }
  }
}
