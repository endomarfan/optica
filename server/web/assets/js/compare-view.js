/**
 * Pure compare-view math (no DOM).
 *
 * Coordinate space: pane top-left origin.
 *   screen = content * k + (tx, ty)
 * Content coords are in frame pixels [0..natW] × [0..natH]
 * (frame = output / after size for honest before/after compare).
 * Display size (CSS px) = (natW * k, natH * k).
 */

/** Absolute pixel scale hard cap (1 = frame 1:1). */
export const MAX_SCALE = 3;

/** Max edge for canvas intermediates when aligning before→after. */
export const ALIGN_MAX_EDGE = 8192;

/**
 * @typedef {{ k: number, tx: number, ty: number }} View
 */

/** Scale that fits frame size into pane (contain, never > 1). */
export function computeFitK(paneW, paneH, natW, natH) {
  if (natW < 1 || natH < 1 || paneW < 1 || paneH < 1) return 1;
  return Math.min(paneW / natW, paneH / natH, 1);
}

export function devicePixelRatioClamped(dpr) {
  const d = Number(dpr);
  if (!Number.isFinite(d) || d < 1) return 1;
  return Math.min(d, 3);
}

export function clampScale(k, fitK, maxK = MAX_SCALE) {
  const lo = fitK > 0 ? fitK : 1e-8;
  const hi = Math.max(lo, maxK);
  return Math.min(hi, Math.max(lo, k));
}

/** "Reads as Fit" — drives the label, cursor and drag-mode choice. */
export function isFitScale(k, fitK) {
  const f = fitK > 0 ? fitK : 1;
  return k <= f * 1.03;
}

/**
 * "Is exactly Fit" — drives the snap-back in [`clampPan`].
 *
 * Must be far tighter than [`isFitScale`]: a 3% dead band swallowed every
 * trackpad wheel step (deltaY ≈ 2–5 → factor ≈ 1.005), so zooming out of Fit
 * with a trackpad was impossible.
 */
export function isAtFitScale(k, fitK) {
  const f = fitK > 0 ? fitK : 1;
  return k <= f * 1.0005;
}

/** Centered fit view. */
export function fitView(paneW, paneH, natW, natH, fitK) {
  const k = fitK > 0 ? fitK : computeFitK(paneW, paneH, natW, natH);
  return {
    k,
    tx: (paneW - natW * k) / 2,
    ty: (paneH - natH * k) / 2,
  };
}

/**
 * Keep some of the image in the pane. At fit scale, snap to center.
 * @param {View} view
 * @returns {View}
 */
export function clampPan(view, paneW, paneH, natW, natH, fitK) {
  let { k, tx, ty } = view;
  if (natW < 1 || natH < 1) return { k, tx, ty };

  if (isAtFitScale(k, fitK)) {
    return fitView(paneW, paneH, natW, natH, fitK);
  }

  const sw = natW * k;
  const sh = natH * k;
  const slack = 40;

  if (sw <= paneW) tx = (paneW - sw) / 2;
  else tx = Math.min(slack, Math.max(paneW - sw - slack, tx));

  if (sh <= paneH) ty = (paneH - sh) / 2;
  else ty = Math.min(slack, Math.max(paneH - sh - slack, ty));

  return { k, tx, ty };
}

/**
 * Core scale+pan transform used by wheel zoom and pinch.
 * Content under (startMx, startMy) in `startView` is placed under (curMx, curMy)
 * at scale nextK.
 *
 * @param {View} startView
 * @returns {View}
 */
export function scaleAboutPoint(
  startView,
  startMx,
  startMy,
  curMx,
  curMy,
  nextK,
  paneW,
  paneH,
  natW,
  natH,
  fitK
) {
  const k0 = startView.k > 0 ? startView.k : fitK;
  const k1 = clampScale(nextK, fitK);
  const cx = (startMx - startView.tx) / k0;
  const cy = (startMy - startView.ty) / k0;
  return clampPan(
    { k: k1, tx: curMx - cx * k1, ty: curMy - cy * k1 },
    paneW,
    paneH,
    natW,
    natH,
    fitK
  );
}

/**
 * Zoom so the content point under (mx, my) stays fixed.
 * @param {View} view
 * @returns {View}
 */
export function zoomToPoint(view, mx, my, nextK, paneW, paneH, natW, natH, fitK) {
  return scaleAboutPoint(
    view,
    mx,
    my,
    mx,
    my,
    nextK,
    paneW,
    paneH,
    natW,
    natH,
    fitK
  );
}

/** CSS pixel size of the content box at scale k. */
export function displaySize(natW, natH, k) {
  return {
    w: Math.max(1, Math.round(natW * k)),
    h: Math.max(1, Math.round(natH * k)),
  };
}

/**
 * Canvas size when rasterizing "before" into the after frame.
 * At least frame size; up to frame×dpr for HiDPI; capped by maxEdge.
 */
export function rasterSizeForAlign(frameW, frameH, dpr, maxEdge = ALIGN_MAX_EDGE) {
  const d = devicePixelRatioClamped(dpr);
  let w = Math.max(frameW, Math.round(frameW * d));
  let h = Math.max(frameH, Math.round(frameH * d));
  const cap = Math.min(1, maxEdge / Math.max(w, h, 1));
  return {
    w: Math.max(1, Math.round(w * cap)),
    h: Math.max(1, Math.round(h * cap)),
  };
}

/** UI label: Fit | 100% | N% (of frame pixels). */
export function zoomLabel(k, fitK) {
  if (isFitScale(k, fitK)) return "Fit";
  if (Math.abs(k - 1) < 0.03) return "100%";
  return Math.round(k * 100) + "%";
}

/**
 * Frame size for compare = **after (output)** when available.
 * Before is scaled into this box so max_edge / format changes stay fair.
 */
export function frameNaturalSize(beforeW, beforeH, afterW, afterH) {
  if (afterW > 0 && afterH > 0) {
    return { natW: afterW, natH: afterH };
  }
  return {
    natW: beforeW || 0,
    natH: beforeH || 0,
  };
}

/** True when before must be rasterized into the after frame. */
export function needsAlign(srcW, srcH, targetW, targetH) {
  return !(srcW === targetW && srcH === targetH && srcW > 0);
}
