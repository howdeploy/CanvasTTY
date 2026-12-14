import { type DuoSurfaceInput, validSurfaceInputs } from "./duoSurface";

// The last 44 rows of a 1280 × 720 in-room monitor belong to the OpenANI dock.
export const OPEN_ANI_SIZE = { width: 1280, height: 676 } as const;

export type OpenAniCommand =
  | { op: "paste" }
  | { op: "rate"; fps: 0 | 8 | 24 | 60 }
  | { op: "input"; events: DuoSurfaceInput[] };

export function parseOpenAniCommand(line: string): OpenAniCommand {
  if (line.length > 65536) throw new Error("OpenANI input exceeded its limit");
  const data: unknown = JSON.parse(line);
  if (data && typeof data === "object" && "op" in data) {
    if (data.op === "paste" && Object.keys(data).length === 1) return { op: "paste" };
    if (data.op === "rate" && "fps" in data && (data.fps === 0 || data.fps === 8 || data.fps === 24 || data.fps === 60)) {
      return { op: "rate", fps: data.fps };
    }
    if (data.op === "input" && "events" in data && validSurfaceInputs(data.events)
      && data.events.every(e => !("key" in e) || ((e.type === "keyDown" || e.type === "keyUp")
        && !Object.hasOwn(Object.prototype, e.key)))) {
      return { op: "input", events: data.events };
    }
  }
  throw new Error("Invalid OpenANI command");
}
