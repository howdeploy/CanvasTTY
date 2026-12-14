import type { NativeImage, Rectangle, WebContents } from "electron";
import type { Socket } from "node:net";

type Frame = { image: NativeImage; area: Rectangle };

// Keep the newest image and all damage since the last write. Never queue whole
// frames behind a slow reader or drop the last paint of a burst.
export class LocalFrames {
  private fps = 0;
  private pending?: Frame;
  private busy = false;
  private last = 0;
  private size = "";
  private timer?: ReturnType<typeof setTimeout>;
  private snapshot?: ReturnType<typeof setTimeout>;
  private generation = 0;
  private readonly throttled: boolean;

  constructor(private readonly web: WebContents, private readonly socket: Socket) {
    this.throttled = web.getBackgroundThrottling();
  }

  rate(fps: number): void {
    if (this.fps === fps) return;
    const active = this.fps > 0;
    this.fps = fps;
    clearTimeout(this.timer);
    this.timer = undefined;
    if (!fps) {
      this.generation++;
      clearTimeout(this.snapshot);
      this.snapshot = undefined;
      this.pending = undefined;
      this.size = "";
      if (!this.web.isDestroyed()) {
        this.web.endFrameSubscription();
        this.web.setBackgroundThrottling(this.throttled);
      }
    } else if (!active) {
      this.web.setBackgroundThrottling(false);
      this.web.beginFrameSubscription(false, (image, dirty) => this.offer(image, dirty));
      this.refresh(60);
    } else this.flush();
  }

  // A hidden compositor can miss the initial presentation or a paint after input.
  refresh(delay = 100): void {
    if (this.snapshot || !this.fps || this.pending) return;
    const generation = this.generation;
    this.snapshot = setTimeout(() => {
      if (this.web.isDestroyed()) return;
      void this.web.capturePage(undefined, { stayHidden: true, stayAwake: true }).then(image => {
        if (generation !== this.generation) return;
        if (image.isEmpty()) {
          this.snapshot = undefined;
          this.refresh(300);
        } else this.offer(image);
      }).catch(() => {
        if (generation === this.generation) this.socket.destroy();
      });
    }, delay);
  }

  private offer(image: NativeImage, dirty?: Rectangle): void {
    if (!this.fps || image.isEmpty()) return;
    clearTimeout(this.snapshot);
    this.snapshot = undefined;
    this.generation++;
    const { width, height } = image.getSize();
    const previous = this.pending?.area;
    let area = { x: 0, y: 0, width, height };
    if (this.size === width + "x" + height && dirty && dirty.width > 0 && dirty.height > 0
      && dirty.x >= 0 && dirty.y >= 0 && dirty.x + dirty.width <= width && dirty.y + dirty.height <= height
      && (!this.pending || (this.pending.image.getSize().width === width && this.pending.image.getSize().height === height))) {
      const { x, y, width: w, height: h } = dirty;
      if (!previous) area = dirty;
      else {
        const left = Math.min(x, previous.x), top = Math.min(y, previous.y);
        area = { x: left, y: top, width: Math.max(x + w, previous.x + previous.width) - left,
          height: Math.max(y + h, previous.y + previous.height) - top };
      }
    }
    this.pending = { image, area };
    this.flush();
  }

  private flush(): void {
    if (!this.fps || !this.pending || this.busy || this.timer || this.socket.destroyed) return;
    const wait = this.last + 1000 / this.fps - performance.now();
    if (wait >= 1) {
      this.timer = setTimeout(() => { this.timer = undefined; this.flush(); }, wait);
      return;
    }
    const { image, area } = this.pending;
    this.pending = undefined;
    this.last = performance.now();
    try {
      const source = image.getSize();
      const scale = Math.min(1, 1920 / source.width, 1080 / source.height);
      const width = Math.max(1, Math.round(source.width * scale));
      const height = Math.max(1, Math.round(source.height * scale));
      const patch = scale === 1 && area.width * area.height < width * height * 0.6;
      const rect = patch ? area : { x: 0, y: 0, width, height };
      const bitmap = patch ? image.crop(rect) : scale === 1 ? image : image.resize({ width, height, quality: "good" });
      const pixels = bitmap.toBitmap({ scaleFactor: 1 });
      if (pixels.length !== rect.width * rect.height * 4) throw Error("Invalid OpenANI bitmap");
      this.size = source.width + "x" + source.height;
      this.busy = true;
      this.socket.write(["OA-FRAME", width, height, rect.x, rect.y, rect.width, rect.height].join(" ") + "\n");
      this.socket.write(pixels, error => {
        this.busy = false;
        if (error) this.socket.destroy();
        else this.flush();
      });
    } catch { this.socket.destroy(); }
  }
}
