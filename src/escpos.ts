// Turns a receipt into bytes a Bluetooth thermal printer understands (ESC/POS).
//
// Cheap printers can't print Burmese text with their built-in fonts, so instead
// of sending text we draw the receipt as a black-and-white picture and send the
// picture ("raster image" command GS v 0). Anything the phone can display, any
// language, prints correctly this way.

export interface PrintLine {
  left?: string;
  right?: string;
  center?: string;
  bold?: boolean;
  big?: boolean;
  small?: boolean;
  /** A dashed separator line. */
  rule?: boolean;
  /** Extra space above this line, in pixels. */
  gap?: number;
}

/** Printable dots per line: 58 mm paper = 384, 80 mm paper = 576. */
export type PaperDots = 384 | 576;

interface Canvas2D {
  width: number;
  height: number;
  getContext(type: "2d"): CanvasRenderingContext2D | null;
}
type MakeCanvas = (w: number, h: number) => Canvas2D;

const browserCanvas: MakeCanvas = (w, h) => {
  const c = document.createElement("canvas");
  c.width = w;
  c.height = h;
  return c;
};

const FONT_FAMILY = `"Noto Sans Myanmar", "Pyidaungsu", "Myanmar Text", "Noto Sans", sans-serif`;

/** Splits text into lines that fit `maxWidth`, breaking at spaces where possible. */
function wrap(ctx: CanvasRenderingContext2D, text: string, maxWidth: number): string[] {
  if (ctx.measureText(text).width <= maxWidth) return [text];
  const out: string[] = [];
  let line = "";
  for (const word of text.split(/(\s+)/)) {
    const next = line + word;
    if (ctx.measureText(next).width <= maxWidth || line === "") {
      line = next;
      // A single word longer than the paper: cut it by characters.
      while (ctx.measureText(line).width > maxWidth && line.length > 1) {
        let cut = line.length - 1;
        while (cut > 1 && ctx.measureText(line.slice(0, cut)).width > maxWidth) cut--;
        out.push(line.slice(0, cut));
        line = line.slice(cut);
      }
    } else {
      out.push(line.trimEnd());
      line = word.trimStart();
    }
  }
  if (line) out.push(line);
  return out;
}

/** Draws the lines onto a white canvas exactly as wide as the paper. */
export function renderLines(lines: PrintLine[], dots: PaperDots, makeCanvas: MakeCanvas = browserCanvas): Canvas2D {
  const base = dots === 384 ? 22 : 28; // font size in dots
  const pad = 4;
  const width = dots;

  const fontFor = (l: PrintLine) =>
    `${l.bold || l.big ? "bold " : ""}${Math.round(base * (l.big ? 1.3 : l.small ? 0.85 : 1))}px ${FONT_FAMILY}`;
  const lineHeight = (l: PrintLine) => Math.round(base * (l.big ? 1.3 : l.small ? 0.85 : 1) * 1.45);

  // First pass: measure, so the canvas can be exactly as tall as needed.
  const measure = makeCanvas(width, 10).getContext("2d")!;
  type Row = { kind: "text"; l: PrintLine; texts: string[]; right?: string } | { kind: "rule"; l: PrintLine };
  const rows: Row[] = [];
  let height = pad;
  for (const l of lines) {
    height += l.gap ?? 0;
    if (l.rule) {
      rows.push({ kind: "rule", l });
      height += Math.round(base * 0.8);
      continue;
    }
    measure.font = fontFor(l);
    const usable = width - pad * 2;
    let texts: string[];
    if (l.center !== undefined) {
      texts = wrap(measure, l.center, usable);
    } else {
      const rightW = l.right ? measure.measureText(l.right).width + 12 : 0;
      texts = wrap(measure, l.left ?? "", Math.max(usable - rightW, usable * 0.4));
    }
    rows.push({ kind: "text", l, texts, right: l.right });
    height += lineHeight(l) * Math.max(texts.length, 1);
  }
  height += pad + 8;

  const canvas = makeCanvas(width, height);
  const ctx = canvas.getContext("2d")!;
  ctx.fillStyle = "#fff";
  ctx.fillRect(0, 0, width, height);
  ctx.fillStyle = "#000";
  ctx.strokeStyle = "#000";
  ctx.textBaseline = "middle";

  let y = pad;
  for (const row of rows) {
    y += row.l.gap ?? 0;
    if (row.kind === "rule") {
      const mid = y + Math.round(base * 0.4);
      for (let x = pad; x < width - pad; x += 8) ctx.fillRect(x, mid, 5, 2);
      y += Math.round(base * 0.8);
      continue;
    }
    const lh = lineHeight(row.l);
    ctx.font = fontFor(row.l);
    row.texts.forEach((t, i) => {
      const cy = y + lh / 2;
      if (row.l.center !== undefined) {
        ctx.textAlign = "center";
        ctx.fillText(t, width / 2, cy);
      } else {
        ctx.textAlign = "left";
        ctx.fillText(t, pad, cy);
        // The amount goes on the last line of a wrapped name.
        if (row.right && i === row.texts.length - 1) {
          ctx.textAlign = "right";
          ctx.fillText(row.right, width - pad, cy);
        }
      }
      y += lh;
    });
    if (row.texts.length === 0) y += lh;
  }
  return canvas;
}

/** Converts the drawing to ESC/POS: initialise, image in bands, feed, cut. */
export function canvasToEscPos(canvas: Canvas2D, opts: { cut?: boolean; openDrawer?: boolean } = {}): Uint8Array {
  const ctx = canvas.getContext("2d")!;
  const { width, height } = canvas;
  const pixels = ctx.getImageData(0, 0, width, height).data;
  const bytesPerRow = Math.ceil(width / 8);
  const out: number[] = [];

  out.push(0x1b, 0x40); // ESC @  reset the printer

  const band = 96; // rows per image command; small bands suit printers with little memory
  for (let top = 0; top < height; top += band) {
    const rows = Math.min(band, height - top);
    // GS v 0  m  xL xH  yL yH  data
    out.push(0x1d, 0x76, 0x30, 0x00, bytesPerRow & 0xff, bytesPerRow >> 8, rows & 0xff, rows >> 8);
    for (let y = top; y < top + rows; y++) {
      for (let bx = 0; bx < bytesPerRow; bx++) {
        let byte = 0;
        for (let bit = 0; bit < 8; bit++) {
          const x = bx * 8 + bit;
          if (x >= width) continue;
          const i = (y * width + x) * 4;
          // Dark enough (and not transparent) = print a dot.
          const lum = 0.299 * pixels[i] + 0.587 * pixels[i + 1] + 0.114 * pixels[i + 2];
          if (pixels[i + 3] > 128 && lum < 150) byte |= 0x80 >> bit;
        }
        out.push(byte);
      }
    }
  }

  out.push(0x1b, 0x64, 0x04); // ESC d 4  feed 4 lines so the receipt clears the cutter
  if (opts.cut !== false) out.push(0x1d, 0x56, 0x42, 0x00); // GS V B 0  partial cut (ignored by printers without a cutter)
  if (opts.openDrawer) out.push(0x1b, 0x70, 0x00, 0x19, 0xfa); // ESC p  pulse the cash drawer port
  return new Uint8Array(out);
}

export function toBase64(bytes: Uint8Array): string {
  let bin = "";
  const chunk = 0x8000;
  for (let i = 0; i < bytes.length; i += chunk) bin += String.fromCharCode(...bytes.subarray(i, i + chunk));
  return btoa(bin);
}
