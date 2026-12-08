/** Shared mutable SPA state */

export const state = {
  queue: [],
  lastQuality: "75",
  renderScheduled: false,
  optimizeAbort: null,
  /** True once the user changed quality / smart / lossless themselves.
   *  Stops a late /api/v1/config response from overwriting their choice. */
  userTouchedSettings: false,

  // Compare / lightbox
  lightboxIdx: null,
  cmpPos: 50,
  /** Saved slider while Space holds "before only". */
  cmpPosBeforeHold: null,
  holdBefore: false,
  cmpDragging: false,
  /** @type {null | "compare" | "pan" | "pinch"} */
  dragMode: null,

  // View: screen = content * k + (tx, ty); content in natural px
  k: 1,
  tx: 0,
  ty: 0,
  natW: 0,
  natH: 0,
  /** Scale that fits natural size into the pane (≤ 1). */
  fitK: 1,

  lbAnim: null,
  lbOpen: false,
  prefersReducedMotion: false,
  // Panel presentation (no CSS scale — only scrim/y/opacity)
  lbState: { scrim: 0, y: 14, opacity: 0 },
};

try {
  state.prefersReducedMotion = window.matchMedia(
    "(prefers-reduced-motion: reduce)"
  ).matches;
} catch (_) {}
