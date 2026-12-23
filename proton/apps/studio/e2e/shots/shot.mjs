// One picture: a page as it is, with numbers on some of its parts.

import { writeFileSync } from "node:fs";
import { join } from "node:path";

/** How every picture is taken. */
export const LOOK = {
  viewport: { width: 1280, height: 800 },
  deviceScaleFactor: 1.5,
  colorScheme: "light",
  reducedMotion: "reduce",
  timezoneId: "UTC",
  locale: "en-GB",
};

/** Numbers on parts of the page: each a locator, or one with where its number
 * goes. */
async function mark(page, parts) {
  const boxes = [];
  for (const part of parts) {
    const { of, side = "left" } = "of" in part ? part : { of: part };
    const box = await of.first().boundingBox({ timeout: 10_000 });
    if (!box) throw new Error(`nothing to mark: ${of}`);
    boxes.push({ ...box, side });
  }
  await page.evaluate((all) => {
    const layer = document.createElement("div");
    layer.id = "shot-marks";
    layer.style.cssText =
      "position:fixed;inset:0;z-index:2147483647;pointer-events:none";
    all.forEach(({ x, y, width, height, side }, i) => {
      const right = Math.min(x + width + 3, innerWidth - 2);
      const bottom = Math.min(y + height + 3, innerHeight - 2);
      const left = Math.max(x - 3, 2);
      const top = Math.max(y - 3, 2);
      const frame = document.createElement("div");
      frame.style.cssText = `position:absolute;left:${left}px;top:${top}px;width:${right - left}px;height:${bottom - top}px;border:2px solid #e8512f;border-radius:8px;box-sizing:border-box`;
      const n = document.createElement("div");
      n.textContent = String(i + 1);
      // Beside the part, or over its edge where the parts are close together.
      const [x0, y0] = {
        left: [left - 19, height > 70 ? top + 4 : (top + bottom) / 2 - 11],
        right: [right - 3, height > 70 ? top + 4 : (top + bottom) / 2 - 11],
        top: [(left + right) / 2 - 11, top - 13],
      }[side];
      const within = (n, max) => Math.min(Math.max(n, 2), max - 24);
      n.style.cssText = `position:absolute;left:${within(x0, innerWidth)}px;top:${within(y0, innerHeight)}px;width:22px;height:22px;border-radius:50%;background:#e8512f;color:white;font:700 13px/22px system-ui;text-align:center;box-shadow:0 0 0 2px white`;
      layer.append(frame, n);
    });
    document.body.append(layer);
  }, boxes);
}

/** Takes the picture `out/name.webp`, with numbers on `parts`. */
export async function shot(page, out, name, parts = []) {
  try {
    // What came up in a corner is not what the picture is about.
    await page.addStyleTag({
      content: "[data-sonner-toaster]{display:none!important}",
    });
    await page.waitForTimeout(400);
    await mark(page, parts);
    const png = await page.screenshot();
    const converter = await page.context().newPage();
    const webp = await converter.evaluate(async (data) => {
      const image = new Image();
      image.src = `data:image/png;base64,${data}`;
      await image.decode();
      const canvas = document.createElement("canvas");
      canvas.width = image.width;
      canvas.height = image.height;
      canvas.getContext("2d").drawImage(image, 0, 0);
      return canvas.toDataURL("image/webp", 0.82).split(",")[1];
    }, png.toString("base64"));
    await converter.close();
    writeFileSync(join(out, `${name}.webp`), Buffer.from(webp, "base64"));
    console.log(`ok: ${name}`);
  } catch (e) {
    throw new Error(`${name}: ${e.message.split("\n").slice(0, 4).join(" ")}`);
  } finally {
    await page.evaluate(() => document.getElementById("shot-marks")?.remove());
  }
}
