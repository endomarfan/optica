/**
 * Before/after frame alignment helpers (canvas + object URLs).
 * Pure view math lives in compare-view.js; DOM wiring in compare.js.
 */

import { needsAlign, rasterSizeForAlign } from "./compare-view.js";

/** Object URL for canvas-aligned "before" (revoked on close / re-open). */
let alignedBeforeUrl = null;

export function getAlignedBeforeUrl() {
  return alignedBeforeUrl;
}

export function revokeAlignedBefore() {
  if (alignedBeforeUrl) {
    URL.revokeObjectURL(alignedBeforeUrl);
    alignedBeforeUrl = null;
  }
}

export function setAlignedBeforeUrl(url) {
  revokeAlignedBefore();
  alignedBeforeUrl = url;
}

/**
 * Rasterize `srcImg` into the after frame (contain + center, high-quality).
 * Bitmap size from rasterSizeForAlign (frame × dpr, capped).
 * @returns {Promise<string|null>} object URL or null if no align needed
 */
export function alignImageToFrame(srcImg, targetW, targetH) {
  // Undecodable source (e.g. HEIC outside Safari): scaling by 0 would give
  // NaN draw sizes, and drawImage silently no-ops into a transparent PNG that
  // then impersonates the "before" layer. Leave the original src in place so
  // the browser shows its broken-image indicator instead.
  if (!srcImg.naturalWidth || !srcImg.naturalHeight) {
    return Promise.resolve(null);
  }
  if (!needsAlign(srcImg.naturalWidth, srcImg.naturalHeight, targetW, targetH)) {
    return Promise.resolve(null);
  }
  const dpr =
    typeof window !== "undefined" ? window.devicePixelRatio || 1 : 1;
  const { w: cw, h: ch } = rasterSizeForAlign(targetW, targetH, dpr);

  const canvas = document.createElement("canvas");
  canvas.width = cw;
  canvas.height = ch;
  const ctx = canvas.getContext("2d");
  if (!ctx) return Promise.resolve(null);
  ctx.imageSmoothingEnabled = true;
  ctx.imageSmoothingQuality = "high";
  const srcW = srcImg.naturalWidth;
  const srcH = srcImg.naturalHeight;
  const s = Math.min(cw / srcW, ch / srcH);
  const dw = srcW * s;
  const dh = srcH * s;
  const ox = (cw - dw) / 2;
  const oy = (ch - dh) / 2;
  ctx.clearRect(0, 0, cw, ch);
  ctx.drawImage(srcImg, ox, oy, dw, dh);

  return new Promise((resolve) => {
    canvas.toBlob(
      (blob) => {
        if (!blob) {
          resolve(null);
          return;
        }
        resolve(URL.createObjectURL(blob));
      },
      "image/png"
    );
  });
}
