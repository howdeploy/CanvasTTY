import { nativeImage, type NativeImage, type WebContents } from "electron";
import type { DuoSurfaceRect } from "../../shared/duoSurface";

export interface DuoNativeLayer extends DuoSurfaceRect {
  image: NativeImage;
}

export async function captureDuoNativeLayer(
  contents: WebContents,
  viewport: DuoSurfaceRect,
  clip: DuoSurfaceRect,
  origin: { x: number; y: number }
): Promise<DuoNativeLayer | null> {
  const x = Math.max(clip.x, viewport.x);
  const y = Math.max(clip.y, viewport.y);
  const width = Math.min(clip.x + clip.width, viewport.x + viewport.width) - x;
  const height = Math.min(clip.y + clip.height, viewport.y + viewport.height) - y;
  if (width <= 0 || height <= 0 || contents.isDestroyed()) return null;
  try {
    const image = await contents.capturePage({ x: x - origin.x, y: y - origin.y, width, height }, {
      stayAwake: true,
      stayHidden: true
    });
    return image.isEmpty() ? null : {
      x: (x - viewport.x) / viewport.width,
      y: (y - viewport.y) / viewport.height,
      width: width / viewport.width,
      height: height / viewport.height,
      image
    };
  } catch {
    // A native view can disappear or lose its compositor surface during capture.
    return null;
  }
}

export function compositeDuoNativeLayers(base: NativeImage, layers: readonly DuoNativeLayer[]): NativeImage {
  if (layers.length === 0) return base;
  const { width, height } = base.getSize();
  const pixels = base.toBitmap();
  if (pixels.length !== width * height * 4) return base;
  for (const layer of layers) {
    const x = Math.round(layer.x * width);
    const y = Math.round(layer.y * height);
    const layerWidth = Math.round((layer.x + layer.width) * width) - x;
    const layerHeight = Math.round((layer.y + layer.height) * height) - y;
    if (layerWidth <= 0 || layerHeight <= 0) continue;
    const foreground = layer.image.resize({ width: layerWidth, height: layerHeight, quality: "good" }).toBitmap();
    if (foreground.length !== layerWidth * layerHeight * 4) continue;
    // Electron's NativeImage bitmap round trip uses premultiplied N32. Both channel orders end in alpha.
    for (let row = 0; row < layerHeight; row += 1) {
      const end = (row + 1) * layerWidth * 4;
      let target = ((y + row) * width + x) * 4;
      for (let source = row * layerWidth * 4; source < end; source += 4, target += 4) {
        const alpha = foreground[source + 3];
        if (alpha === 0) continue;
        const remaining = (255 - alpha) / 255;
        for (let channel = 0; channel < 4; channel += 1) {
          pixels[target + channel] = foreground[source + channel] + Math.round(pixels[target + channel] * remaining);
        }
      }
    }
  }
  return nativeImage.createFromBitmap(pixels, { width, height });
}
