// Pulls the latest emulator frame from Rust and draws it on a canvas.
import { api } from "../api";

export function createScreen(canvas: HTMLCanvasElement, onResize: (w: number, h: number) => void) {
  const ctx = canvas.getContext("2d", { alpha: false })!;
  let last = 0;
  let image: ImageData | null = null;
  let busy = false;
  let shown = 0;

  return {
    /** Call once per animation frame. */
    async pull() {
      if (busy) return;
      busy = true;
      try {
        const buf = await api.getFrame(last);
        const v = new DataView(buf);
        const w = v.getUint16(0, true);
        const h = v.getUint16(2, true);
        const counter = v.getUint32(4, true);
        if (counter !== last && w > 0 && buf.byteLength >= 8 + w * h * 4) {
          last = counter;
          if (!image || image.width !== w || image.height !== h) {
            canvas.width = w;
            canvas.height = h;
            image = ctx.createImageData(w, h);
            onResize(w, h);
          }
          image.data.set(new Uint8ClampedArray(buf, 8, w * h * 4));
          ctx.putImageData(image, 0, 0);
          shown++;
        }
      } finally {
        busy = false;
      }
    },
    /** Frames drawn since the last call. */
    takeShown() {
      const n = shown;
      shown = 0;
      return n;
    },
  };
}
