/**
 * Before/after lightbox — DOM + input wiring.
 * View math: compare-view.js · align: compare-align.js
 */

import { $, AFTER_EAGER_MAX, fmtBytes, fmtLabel, mimeForFormat } from "./util.js";
import { multiSpring } from "./motion.js";
import { state } from "./state.js";
import {
  clampPan,
  clampScale,
  computeFitK,
  displaySize,
  fitView,
  frameNaturalSize,
  isFitScale,
  needsAlign,
  scaleAboutPoint,
  zoomLabel,
  zoomToPoint,
} from "./compare-view.js";
import {
  alignImageToFrame,
  revokeAlignedBefore,
  setAlignedBeforeUrl,
} from "./compare-align.js";
import { createCompareInput } from "./compare-input.js";

// --- blob URLs ---------------------------------------------------------------

export function ensureAfterUrl(item) {
  if (item.afterUrl) return item.afterUrl;
  if (!item.blobData) return null;
  const mime = mimeForFormat(item.result && item.result.output_format);
  item.afterUrl = URL.createObjectURL(new Blob([item.blobData], { type: mime }));
  return item.afterUrl;
}

/** Eager object URL after optimize (skip huge buffers). */
export function maybeSetAfterUrl(item) {
  if (item.afterUrl) {
    URL.revokeObjectURL(item.afterUrl);
    item.afterUrl = null;
  }
  if (!item.blobData || item.blobData.byteLength > AFTER_EAGER_MAX) return;
  ensureAfterUrl(item);
}

// --- DOM helpers -------------------------------------------------------------

function applyLightboxPresentation(s) {
  const lb = $("lightbox");
  if (!lb) return;
  lb.style.setProperty("--lb-scrim", String(s.scrim));
  lb.style.setProperty("--lb-y", s.y + "px");
  lb.style.setProperty("--lb-opacity", String(s.opacity));
}

function setComparePos(pct) {
  let p = Number(pct);
  if (!Number.isFinite(p)) p = 50;
  p = Math.max(0, Math.min(100, p));
  state.cmpPos = p;
  // Space-hold forces full "before" visually without losing saved slider.
  const visual = state.holdBefore ? 100 : p;
  const frame = $("cmpFrame");
  const cmp = $("cmp");
  if (frame) frame.style.setProperty("--cmp", String(visual));
  if (cmp) cmp.setAttribute("aria-valuenow", String(Math.round(visual)));
  document.getElementById("cmp")?.classList.toggle("is-hold-before", !!state.holdBefore);
  const badge = document.querySelector(".cmp-badge-before");
  if (badge) {
    badge.textContent = state.holdBefore ? "До · Space" : "До";
  }
}

function setHoldBefore(on) {
  if (on) {
    if (!state.holdBefore) {
      state.cmpPosBeforeHold = state.cmpPos;
      state.holdBefore = true;
    }
  } else if (state.holdBefore) {
    state.holdBefore = false;
    const restore =
      state.cmpPosBeforeHold != null ? state.cmpPosBeforeHold : state.cmpPos;
    state.cmpPosBeforeHold = null;
    setComparePos(restore);
    return;
  }
  setComparePos(state.cmpPos);
}

function clientXToComparePct(clientX) {
  const frame = $("cmpFrame");
  if (!frame) return state.cmpPos;
  const rect = frame.getBoundingClientRect();
  if (rect.width < 1) return state.cmpPos;
  return Math.max(0, Math.min(100, ((clientX - rect.left) / rect.width) * 100));
}

function imgReady(img) {
  if (img.complete && img.naturalWidth > 0) return Promise.resolve();
  return new Promise((resolve) => {
    const done = () => {
      img.removeEventListener("load", done);
      img.removeEventListener("error", done);
      resolve();
    };
    img.addEventListener("load", done);
    img.addEventListener("error", done);
  });
}

// --- layout ------------------------------------------------------------------

/**
 * Force #cmp to fill #lbStage. Call only on open / resize — not every pan tick.
 */
function ensurePaneSize() {
  const stage = $("lbStage");
  const cmp = $("cmp");
  if (!stage || !cmp) return { w: 640, h: 480 };

  let w = stage.clientWidth;
  let h = stage.clientHeight;
  if (w < 40 || h < 40) {
    const panel = document.querySelector(".lb-panel");
    const top = document.querySelector(".lb-top");
    if (panel) {
      const topH = top ? top.offsetHeight : 56;
      w = Math.max(w, panel.clientWidth);
      h = Math.max(h, panel.clientHeight - topH);
    }
  }
  w = Math.max(120, w);
  h = Math.max(120, h);
  cmp.style.boxSizing = "border-box";
  cmp.style.width = w + "px";
  cmp.style.height = h + "px";
  return { w, h };
}

/** Read #cmp metrics (no DOM writes). */
function readPane() {
  const cmp = $("cmp");
  if (!cmp) return { w: 640, h: 480, left: 0, top: 0, sx: 1, sy: 1 };
  const r = cmp.getBoundingClientRect();
  const cw = Math.max(1, cmp.clientWidth || r.width || 1);
  const ch = Math.max(1, cmp.clientHeight || r.height || 1);
  return {
    w: cw,
    h: ch,
    left: r.left,
    top: r.top,
    sx: r.width / cw || 1,
    sy: r.height / ch || 1,
  };
}

function localXY(clientX, clientY) {
  const p = readPane();
  return {
    x: (clientX - p.left) / p.sx,
    y: (clientY - p.top) / p.sy,
  };
}

function getView() {
  return { k: state.k, tx: state.tx, ty: state.ty };
}

function setView(view) {
  state.k = view.k;
  state.tx = view.tx;
  state.ty = view.ty;
  applyView();
}

function applyView() {
  const vp = $("cmpViewport");
  const label = $("zoomLabel");
  const cmp = $("cmp");
  const k = state.k > 0 ? state.k : state.fitK;

  if (vp && state.natW > 0 && state.natH > 0) {
    const { w, h } = displaySize(state.natW, state.natH, k);
    vp.style.boxSizing = "border-box";
    vp.style.maxWidth = "none";
    vp.style.maxHeight = "none";
    vp.style.width = w + "px";
    vp.style.height = h + "px";
    vp.style.transformOrigin = "0 0";
    vp.style.transform = `translate(${state.tx}px, ${state.ty}px)`;
  }

  if (label) label.textContent = zoomLabel(k, state.fitK);
  if (cmp) {
    const z = !isFitScale(k, state.fitK);
    cmp.classList.toggle("is-zoomed", z);
    cmp.style.cursor = z ? "grab" : "ew-resize";
  }
}

function resetView() {
  ensurePaneSize();
  const p = readPane();
  setView(fitView(p.w, p.h, state.natW, state.natH, state.fitK));
}

/** Single zoom entrypoint for wheel / buttons / pinch / dblclick. */
function zoomAtClient(clientX, clientY, nextK) {
  // Layout may not have finished yet (slow HEIC / first open).
  // Pass the live id: a layout without one would apply its async align result
  // even after the viewer moved to another file.
  if (state.natW < 1) {
    ensurePaneSize();
    layoutContent(state.lightboxIdx);
  }
  if (state.natW < 1) return;

  const p = readPane();
  // Treat null/undefined the same — button handlers omit coords on purpose.
  const usePoint =
    clientX != null &&
    clientY != null &&
    Number.isFinite(clientX) &&
    Number.isFinite(clientY);
  const { x, y } = usePoint
    ? localXY(clientX, clientY)
    : { x: p.w / 2, y: p.h / 2 };

  setView(
    zoomToPoint(
      getView(),
      x,
      y,
      nextK,
      p.w,
      p.h,
      state.natW,
      state.natH,
      state.fitK
    )
  );
}

function zoomBy(factor, clientX, clientY) {
  const k0 = state.k > 0 ? state.k : state.fitK || 1;
  zoomAtClient(clientX, clientY, k0 * factor);
}

/**
 * Frame = after (output) size. Scale "before" into that box when dims differ
 * so max_edge / format changes stay pixel-aligned for fair compare.
 * @param {number|null} openId — lightboxIdx when this layout was requested
 */
async function layoutContent(openId) {
  const before = $("cmpBefore");
  const after = $("cmpAfter");
  if (!before || !after) return false;

  const { natW, natH } = frameNaturalSize(
    before.naturalWidth || 0,
    before.naturalHeight || 0,
    after.naturalWidth || 0,
    after.naturalHeight || 0
  );
  if (natW < 1 || natH < 1) return false;

  // A missing id must never mean "always valid" — that is what let a stale
  // align overwrite another item's before layer.
  const stillOpen = () => openId != null && state.lightboxIdx === openId;

  // Align original into output frame (async canvas) when needed.
  if (
    after.naturalWidth > 0 &&
    needsAlign(before.naturalWidth, before.naturalHeight, natW, natH)
  ) {
    try {
      const url = await alignImageToFrame(before, natW, natH);
      if (!stillOpen()) {
        if (url) URL.revokeObjectURL(url);
        return false;
      }
      if (url) {
        setAlignedBeforeUrl(url);
        await new Promise((resolve) => {
          const done = () => {
            before.removeEventListener("load", done);
            before.removeEventListener("error", done);
            resolve();
          };
          before.addEventListener("load", done);
          before.addEventListener("error", done);
          before.src = url;
        });
        if (!stillOpen()) return false;
      }
    } catch (err) {
      console.warn("[compare] align before→after failed", err);
    }
  }

  if (!stillOpen()) return false;

  state.natW = natW;
  state.natH = natH;

  const size = ensurePaneSize();
  state.fitK = computeFitK(size.w, size.h, natW, natH);
  setView(fitView(size.w, size.h, natW, natH, state.fitK));
  return true;
}

// --- focus management (role="dialog" aria-modal) -----------------------------

const FOCUSABLE =
  'button:not([disabled]), [href], input:not([disabled]), select:not([disabled]), [tabindex]:not([tabindex="-1"])';

let lastFocusedBeforeOpen = null;

/** Keep Tab inside the panel while the modal is open. */
function trapFocus(e) {
  if (e.key !== "Tab" || state.lightboxIdx == null) return;
  const panel = document.querySelector(".lb-panel");
  if (!panel) return;
  const items = [...panel.querySelectorAll(FOCUSABLE)].filter(
    (el) => el.offsetParent !== null || el === document.activeElement
  );
  if (!items.length) return;
  const first = items[0];
  const last = items[items.length - 1];
  if (e.shiftKey && document.activeElement === first) {
    e.preventDefault();
    last.focus();
  } else if (!e.shiftKey && document.activeElement === last) {
    e.preventDefault();
    first.focus();
  } else if (!panel.contains(document.activeElement)) {
    e.preventDefault();
    first.focus();
  }
}

document.addEventListener("keydown", trapFocus);

function captureFocusIntoDialog() {
  lastFocusedBeforeOpen =
    document.activeElement instanceof HTMLElement ? document.activeElement : null;
  // The slider itself carries every documented shortcut (Space / arrows / zoom).
  const target = $("cmp") || document.querySelector(".lb-panel");
  if (target) target.focus({ preventScroll: true });
}

function restoreFocusAfterClose() {
  const el = lastFocusedBeforeOpen;
  lastFocusedBeforeOpen = null;
  if (el && el !== document.body && document.contains(el) && !el.disabled) {
    el.focus({ preventScroll: true });
  }
  // Focus must never stay inside the panel we are about to hide — if the
  // opener is gone or was never focusable, drop back to the document instead.
  const lb = $("lightbox");
  const active = document.activeElement;
  if (lb && active instanceof HTMLElement && lb.contains(active)) active.blur();
}

// --- lightbox chrome ---------------------------------------------------------

function showLightboxShell() {
  const lb = $("lightbox");
  lb.classList.remove("hidden");
  lb.hidden = false;
  lb.classList.add("is-open");
  document.body.classList.add("lb-open");
}

function hideLightboxShell() {
  const lb = $("lightbox");
  lb.classList.remove("is-open");
  lb.classList.add("hidden");
  lb.hidden = true;
  document.body.classList.remove("lb-open");
}

function animateLightboxOpen() {
  if (state.lbAnim) state.lbAnim.cancel();
  state.lbOpen = true;
  showLightboxShell();
  applyLightboxPresentation(state.lbState);

  if (state.prefersReducedMotion) {
    state.lbState.scrim = 1;
    state.lbState.y = 0;
    state.lbState.opacity = 1;
    applyLightboxPresentation(state.lbState);
    return;
  }

  state.lbAnim = multiSpring([
    {
      get: () => state.lbState.scrim,
      set: (v) => {
        state.lbState.scrim = v;
        applyLightboxPresentation(state.lbState);
      },
      target: 1,
      response: 0.32,
      damping: 1,
    },
    {
      get: () => state.lbState.opacity,
      set: (v) => {
        state.lbState.opacity = v;
        applyLightboxPresentation(state.lbState);
      },
      target: 1,
      response: 0.28,
      damping: 1,
    },
    {
      get: () => state.lbState.y,
      set: (v) => {
        state.lbState.y = v;
        applyLightboxPresentation(state.lbState);
      },
      target: 0,
      response: 0.35,
      damping: 1,
    },
  ]);
}

function animateLightboxClose(done) {
  if (state.lbAnim) state.lbAnim.cancel();
  state.lbOpen = false;

  if (state.prefersReducedMotion) {
    state.lbState.scrim = 0;
    state.lbState.y = 8;
    state.lbState.opacity = 0;
    applyLightboxPresentation(state.lbState);
    hideLightboxShell();
    if (done) done();
    return;
  }

  state.lbAnim = multiSpring(
    [
      {
        get: () => state.lbState.scrim,
        set: (v) => {
          state.lbState.scrim = v;
          applyLightboxPresentation(state.lbState);
        },
        target: 0,
        response: 0.28,
        damping: 1,
      },
      {
        get: () => state.lbState.opacity,
        set: (v) => {
          state.lbState.opacity = v;
          applyLightboxPresentation(state.lbState);
        },
        target: 0,
        response: 0.25,
        damping: 1,
      },
      {
        get: () => state.lbState.y,
        set: (v) => {
          state.lbState.y = v;
          applyLightboxPresentation(state.lbState);
        },
        target: 10,
        response: 0.3,
        damping: 1,
      },
    ],
    () => {
      hideLightboxShell();
      if (done) done();
    }
  );
}

// --- resize lifecycle --------------------------------------------------------

let paneObs = null;
let lastPaneKey = "";
let layoutTimer = 0;

function stopPaneObserver() {
  if (paneObs) {
    paneObs.disconnect();
    paneObs = null;
  }
  clearTimeout(layoutTimer);
  layoutTimer = 0;
  lastPaneKey = "";
}

function startPaneObserver() {
  stopPaneObserver();
  if (typeof ResizeObserver === "undefined") return;
  const stage = $("lbStage");
  if (!stage) return;

  paneObs = new ResizeObserver(() => {
    if (state.lightboxIdx == null || state.natW < 1) return;
    clearTimeout(layoutTimer);
    layoutTimer = setTimeout(() => {
      ensurePaneSize();
      const p = readPane();
      const key = Math.round(p.w) + "x" + Math.round(p.h);
      if (key === lastPaneKey) return;
      lastPaneKey = key;

      // Recompute fit only — keep aligned bitmaps; don't re-canvas on resize.
      const prevK = state.k;
      const zoomed = !isFitScale(prevK, state.fitK);
      state.fitK = computeFitK(p.w, p.h, state.natW, state.natH);
      if (zoomed) {
        setView(
          zoomToPoint(
            getView(),
            p.w / 2,
            p.h / 2,
            prevK,
            p.w,
            p.h,
            state.natW,
            state.natH,
            state.fitK
          )
        );
      } else {
        setView(fitView(p.w, p.h, state.natW, state.natH, state.fitK));
      }
    }, 50);
  });
  paneObs.observe(stage);
}

function scheduleLayout(openId) {
  const run = async () => {
    if (state.lightboxIdx !== openId) return;
    ensurePaneSize();
    const p = readPane();
    lastPaneKey = Math.round(p.w) + "x" + Math.round(p.h);
    const ok = await layoutContent(openId);
    if (!ok && state.lightboxIdx === openId) {
      setTimeout(() => {
        if (state.lightboxIdx === openId) {
          ensurePaneSize();
          layoutContent(openId);
        }
      }, 80);
    }
  };
  requestAnimationFrame(() => requestAnimationFrame(run));
}

// --- public open / close -----------------------------------------------------

export function openCompare(idx) {
  const item = state.queue[idx];
  if (!item || item.status !== "done" || !item.blobData) return;

  state.lightboxIdx = idx;
  setHoldBefore(false);
  revokeAlignedBefore();

  const afterUrl = ensureAfterUrl(item);
  const beforeUrl = item.thumbUrl;
  if (!beforeUrl || !afterUrl) return;

  $("lbName").textContent = item.file.name;
  const r = item.result;
  $("lbSub").textContent = `${fmtBytes(r.original_size)} → ${fmtBytes(
    r.optimized_size
  )} · −${Number(r.savings_percent).toFixed(1)}% · ${fmtLabel(
    r.original_format
  )} → ${fmtLabel(r.output_format)}`;

  const before = $("cmpBefore");
  const after = $("cmpAfter");
  const vp = $("cmpViewport");
  if (vp) {
    vp.style.width = "";
    vp.style.height = "";
    vp.style.transform = "";
  }

  before.src = beforeUrl;
  after.src = afterUrl;
  before.alt = "До: " + item.file.name;
  after.alt = "После: " + item.file.name;

  setComparePos(50);
  state.k = 1;
  state.tx = 0;
  state.ty = 0;
  state.natW = 0;
  state.natH = 0;
  state.fitK = 1;

  if (!state.lbOpen && state.lbState.opacity < 0.02) {
    state.lbState.scrim = 0;
    state.lbState.y = 12;
    state.lbState.opacity = 0;
  }
  animateLightboxOpen();
  startPaneObserver();
  captureFocusIntoDialog();

  const openId = idx;
  Promise.all([imgReady(before), imgReady(after)]).then(() => {
    scheduleLayout(openId);
  });
}

export function closeLightbox() {
  const idx = state.lightboxIdx;
  state.lightboxIdx = null;
  state.cmpDragging = false;
  state.dragMode = null;
  // Space listeners stay for app lifetime (guarded by lbOpen / lightboxIdx).
  // holdAbort only tears them down when setupCompareDrag re-inits.
  setHoldBefore(false);
  stopPaneObserver();
  restoreFocusAfterClose();

  animateLightboxClose(() => {
    if (idx == null || state.lightboxIdx == null) {
      $("cmpBefore").removeAttribute("src");
      $("cmpAfter").removeAttribute("src");
    }
    revokeAlignedBefore();
    state.k = 1;
    state.tx = 0;
    state.ty = 0;
    state.natW = 0;
    state.natH = 0;
    state.fitK = 1;
    const vp = $("cmpViewport");
    if (vp) {
      vp.style.width = "";
      vp.style.height = "";
      vp.style.transform = "";
    }
    const cmp = $("cmp");
    if (cmp) {
      cmp.style.width = "";
      cmp.style.height = "";
      cmp.classList.remove("is-hold-before");
    }
  });
}

const compareInput = createCompareInput({
  $,
  state,
  setComparePos,
  setHoldBefore,
  clientXToComparePct,
  localXY,
  readPane,
  setView,
  zoomBy,
  zoomAtClient,
  resetView,
  clampPan,
  scaleAboutPoint,
  isFitScale,
});

export const setupCompareDrag = compareInput.setupCompareDrag;
export const setupZoomButtons = compareInput.setupZoomButtons;
