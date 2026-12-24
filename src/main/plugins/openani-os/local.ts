import { app, dialog, type BrowserWindow } from "electron";
import { randomBytes } from "node:crypto";
import { readFile, rename, unlink, writeFile } from "node:fs/promises";
import { createServer, type Socket } from "node:net";
import { join } from "node:path";
import { IPC, type LocaleId } from "../../../shared/contracts";
import { parseOpenAniCommand, type OpenAniCommand } from "../../../shared/openAniOs";
import { canvasLinkActive } from "../../services/canvasLink";
import {
  closeServer, createUnixEndpoint, listenOnEndpoint, removeEndpoint, tokenDigest, tokenMatches
} from "../../services/gatewaySocket";
import { disconnectOpenAni, readWindowState, setOpenAniSession } from "../../windowState";
import { LocalFrames } from "./frames";
import { OpenAniInput } from "./input";

async function ask(window: BrowserWindow, ru: boolean, signal: AbortSignal): Promise<boolean> {
  if (window.isMinimized()) window.restore();
  window.show();
  window.focus();
  const { response } = await dialog.showMessageBox(window, {
    type: "question", title: "CanvasTTY · OpenANI OS", signal,
    message: ru ? "Разрешить игре управлять этим окном CanvasTTY?" : "Let the game control this CanvasTTY window?",
    detail: ru
      ? "Подтверждай, только если открыл CanvasTTY в OpenANImates. Игра увидит содержимое окна и сможет вводить команды в твои терминалы. Доступ действует до отключения в заголовке окна или выхода из игры."
      : "Allow only if you just opened CanvasTTY in OpenANImates. The game can see this window and type commands into your terminals. Access ends when you disconnect in the title bar or quit the game.",
    buttons: ru ? ["Отказать", "Разрешить"] : ["Deny", "Allow"],
    defaultId: 0, cancelId: 0, noLink: true
  });
  return response === 1 && !signal.aborted;
}

function isMove(command?: OpenAniCommand): boolean {
  return command?.op === "input" && command.events.length === 1 && command.events[0].type === "mouseMove";
}

export interface LocalOpenAniController {
  setEnabled(enabled: boolean): Promise<void>;
  close(): Promise<void>;
}

// The local token only permits a request. Each new transport needs its own
// native confirmation before it can read a pixel or send an input event.
export async function installLocalOpenAni(
  window: BrowserWindow,
  locale: () => LocaleId,
  onClosed?: () => void
): Promise<() => Promise<void>> {
  const web = window.webContents;
  const unix = process.platform !== "win32";
  const { endpoint, ownedRuntimeDirectory } = unix
    ? await createUnixEndpoint("openani.sock", "canvastty-openani-")
    : { endpoint: "\\\\.\\pipe\\canvastty-openani-" + randomBytes(16).toString("hex"), ownedRuntimeDirectory: null };
  const path = join(app.getPath("userData"), "openani-os-session.json");
  const temporary = path + "." + randomBytes(8).toString("hex");
  const token = randomBytes(32).toString("hex");
  const digest = tokenDigest(token);
  let owner: Socket | undefined;
  let closed = false;
  const server = createServer(socket => {
    socket.on("error", () => socket.destroy());
    socket.setEncoding("utf8");
    socket.setTimeout(4000, () => socket.destroy());
    let pending = "";
    let authorized = false;
    let stopped = false;
    let interactive = false;
    let draining = false;
    const abort = new AbortController();
    const queue: OpenAniCommand[] = [];
    const input = new OpenAniInput(web, () => window.getContentBounds());
    const frames = new LocalFrames(web, socket);
    const publish = (streaming: boolean) => {
      if (web.isDestroyed() || window.isDestroyed()) return;
      setOpenAniSession(window, stopped ? undefined : { disconnect: () => stop("revoked"), streaming });
      web.send(IPC.windowState, readWindowState(window));
    };
    const stop = (reason?: string) => {
      if (stopped) return;
      stopped = true;
      abort.abort();
      queue.length = 0;
      if (owner === socket) {
        owner = undefined;
        if (authorized) {
          frames.rate(0);
          publish(false);
          if (interactive) void input.detach();
        }
      }
      if (!socket.destroyed) {
        if (reason) socket.end("OA-ERROR " + reason + "\n");
        else socket.destroy();
      }
    };
    socket.once("close", () => stop());
    socket.once("end", () => stop());

    async function authorize(): Promise<void> {
      if (closed || owner || canvasLinkActive() || web.debugger.isAttached()) return stop("busy");
      owner = socket;
      socket.setTimeout(120000);
      socket.write("OA-WAIT\n");
      if (!await ask(window, locale() === "ru", abort.signal)) return stop("denied");
      if (closed || stopped || socket.destroyed || web.isDestroyed()) return;
      if (canvasLinkActive() || web.debugger.isAttached()) return stop("busy");
      socket.setTimeout(0);
      authorized = true;
      publish(false);
      socket.write("OA-OS 2\n");
    }

    async function drain(): Promise<void> {
      draining = true;
      while (queue.length && !stopped) {
        const command = queue.shift()!;
        if (command.op === "rate") {
          const active = command.fps > 8;
          if (active !== interactive) {
            if (active && web.debugger.isAttached()) return stop("busy");
            interactive = active;
            if (active) await input.focus();
            else await input.detach();
            if (stopped) return;
          }
          frames.rate(command.fps);
          publish(command.fps > 0);
        } else if (interactive) {
          if (command.op === "paste") web.paste();
          else await input.deliver(command.events, () => !stopped);
          if (!stopped) frames.refresh();
        }
      }
      draining = false;
    }

    socket.on("data", chunk => {
      if (stopped) return;
      try {
        const lines = (pending + chunk).split("\n");
        pending = lines.pop()!;
        if (pending.length > 65536) return stop("input");
        for (const line of lines) {
          if (!authorized) {
            const hello = /^OA-CONNECT 2 ([0-9a-f]{64})$/.exec(line);
            if (owner === socket || !hello || !tokenMatches(hello[1], digest)) return stop();
            void authorize().catch(() => stop("denied"));
            continue;
          }
          const command = parseOpenAniCommand(line);
          if (isMove(command) && isMove(queue.at(-1))) queue.pop();
          if (queue.length >= 64) return stop("input");
          queue.push(command);
        }
        if (queue.length && !draining) void drain().catch(() => stop("input"));
      } catch { stop("input"); }
    });
  });
  server.maxConnections = 4;
  const onWindowClosed = () => void close();
  async function close(): Promise<void> {
    if (closed) return;
    closed = true;
    if (!window.isDestroyed()) {
      window.removeListener("closed", onWindowClosed);
      disconnectOpenAni(window);
    }
    owner?.destroy();
    digest.fill(0);
    await closeServer(server);
    await removeEndpoint(endpoint, ownedRuntimeDirectory, { socketFile: unix, ignoreErrors: true });
    await unlink(temporary).catch(() => undefined);
    const descriptor = await readFile(path, "utf8").catch(() => "");
    if (descriptor.includes(JSON.stringify(endpoint))) await unlink(path).catch(() => undefined);
    onClosed?.();
  }
  try {
    await listenOnEndpoint(server, endpoint);
    await writeFile(temporary, JSON.stringify({ version: 2, endpoint, token }), { flag: "wx", mode: 0o600 });
    await rename(temporary, path);
    if (window.isDestroyed()) await close();
    else window.once("closed", onWindowClosed);
    return close;
  } catch (error) {
    await close();
    throw error;
  }
}

export function createLocalOpenAniController(
  getWindow: () => BrowserWindow | null,
  locale: () => LocaleId,
  onError?: (error: unknown) => void
): LocalOpenAniController {
  let stopCurrent: (() => Promise<void>) | null = null;
  let desired = false;
  let disposed = false;
  let transition = Promise.resolve();

  const sync = (): Promise<void> => {
    transition = transition.then(async () => {
      if (disposed || !desired) {
        if (stopCurrent) {
          const stop = stopCurrent;
          stopCurrent = null;
          await stop().catch(() => undefined);
        }
        return;
      }
      if (stopCurrent) return;
      const window = getWindow();
      if (!window || window.isDestroyed()) return;
      try {
        stopCurrent = await installLocalOpenAni(window, locale, () => {
          stopCurrent = null;
        });
      } catch (error) {
        stopCurrent = null;
        onError?.(error);
      }
    });
    return transition;
  };

  return {
    setEnabled(enabled: boolean): Promise<void> {
      desired = enabled;
      return sync();
    },
    close(): Promise<void> {
      disposed = true;
      desired = false;
      return sync();
    }
  };
}
