/**
 * Node smoke tests for pure compare-view math.
 * Run: node server/web/assets/js/compare-view.test.js
 */

import {
  clampPan,
  clampScale,
  computeFitK,
  devicePixelRatioClamped,
  displaySize,
  fitView,
  frameNaturalSize,
  isAtFitScale,
  isFitScale,
  needsAlign,
  rasterSizeForAlign,
  scaleAboutPoint,
  zoomLabel,
  zoomToPoint,
} from "./compare-view.js";

function assert(cond, msg) {
  if (!cond) throw new Error(msg || "assert failed");
}

function almost(a, b, eps = 1e-6) {
  return Math.abs(a - b) <= eps;
}

// fitK contain
{
  const k = computeFitK(1000, 500, 2000, 1000);
  assert(almost(k, 0.5), `fitK expected 0.5 got ${k}`);
  assert(computeFitK(1000, 500, 100, 50) === 1, "small image not upscaled");
}

// fitView centers
{
  const v = fitView(1000, 800, 2000, 1000, 0.5);
  assert(almost(v.k, 0.5), "fit k");
  assert(almost(v.tx, 0), `tx ${v.tx}`);
  assert(almost(v.ty, 150), `ty ${v.ty}`);
}

// zoomToPoint keeps focal content under cursor
{
  const fitK = 0.5;
  let v = fitView(1000, 800, 2000, 1000, fitK);
  const mx = 500;
  const my = 400;
  const cx0 = (mx - v.tx) / v.k;
  const cy0 = (my - v.ty) / v.k;
  v = zoomToPoint(v, mx, my, 1.0, 1000, 800, 2000, 1000, fitK);
  const cx1 = (mx - v.tx) / v.k;
  const cy1 = (my - v.ty) / v.k;
  assert(almost(cx0, cx1, 1e-4), `focal x ${cx0} vs ${cx1}`);
  assert(almost(cy0, cy1, 1e-4), `focal y ${cy0} vs ${cy1}`);
  assert(almost(v.k, 1), `k ${v.k}`);
}

// scaleAboutPoint: pinch moves mid while scaling (shared by wheel + pinch)
{
  const fitK = 0.5;
  const start = fitView(1000, 800, 2000, 1000, fitK);
  const startMx = 500;
  const startMy = 400;
  const curMx = 520;
  const curMy = 410;
  const cx0 = (startMx - start.tx) / start.k;
  const cy0 = (startMy - start.ty) / start.k;
  const v = scaleAboutPoint(
    start,
    startMx,
    startMy,
    curMx,
    curMy,
    1.0,
    1000,
    800,
    2000,
    1000,
    fitK
  );
  const cx1 = (curMx - v.tx) / v.k;
  const cy1 = (curMy - v.ty) / v.k;
  assert(almost(cx0, cx1, 1e-4), `pinch focal x ${cx0} vs ${cx1}`);
  assert(almost(cy0, cy1, 1e-4), `pinch focal y ${cy0} vs ${cy1}`);
  assert(almost(v.k, 1), `pinch k ${v.k}`);
  // zoomToPoint is the fixed-point special case
  const z = zoomToPoint(start, startMx, startMy, 1.0, 1000, 800, 2000, 1000, fitK);
  const same = scaleAboutPoint(
    start,
    startMx,
    startMy,
    startMx,
    startMy,
    1.0,
    1000,
    800,
    2000,
    1000,
    fitK
  );
  assert(almost(z.tx, same.tx) && almost(z.ty, same.ty) && almost(z.k, same.k));
}

// rasterSizeForAlign: at least frame, ×dpr, capped
{
  const a = rasterSizeForAlign(1000, 500, 1);
  assert(a.w === 1000 && a.h === 500, `dpr1 ${a.w}x${a.h}`);
  const b = rasterSizeForAlign(1000, 500, 2);
  assert(b.w === 2000 && b.h === 1000, `dpr2 ${b.w}x${b.h}`);
  const c = rasterSizeForAlign(10000, 8000, 3, 8192);
  assert(c.w <= 8192 && c.h <= 8192, `cap ${c.w}x${c.h}`);
  assert(c.w >= 1 && c.h >= 1);
}

// clampScale respects fit floor
{
  assert(almost(clampScale(0.1, 0.5), 0.5), "floor");
  assert(almost(clampScale(10, 0.5, 3), 3), "ceil");
}

// isFitScale / labels
{
  assert(isFitScale(0.5, 0.5));
  assert(isFitScale(0.51, 0.5));
  assert(!isFitScale(1, 0.5));
  assert(zoomLabel(0.5, 0.5) === "Fit");
  assert(zoomLabel(1, 0.5) === "100%");
  assert(zoomLabel(0.75, 0.5) === "75%");
}

// displaySize
{
  const d = displaySize(2000, 1000, 0.5);
  assert(d.w === 1000 && d.h === 500);
}

// frame = after (output) preferred
{
  const f = frameNaturalSize(4000, 3000, 1920, 1080);
  assert(f.natW === 1920 && f.natH === 1080, "prefer after");
  const g = frameNaturalSize(4000, 3000, 0, 0);
  assert(g.natW === 4000 && g.natH === 3000, "fallback before");
}

// needsAlign
{
  assert(needsAlign(4000, 3000, 1920, 1080));
  assert(!needsAlign(1920, 1080, 1920, 1080));
}

// dpr clamp
{
  assert(devicePixelRatioClamped(1) === 1);
  assert(devicePixelRatioClamped(2) === 2);
  assert(devicePixelRatioClamped(4) === 3);
  assert(devicePixelRatioClamped(0.5) === 1);
}

// clampPan at fit snaps center
{
  const fitK = 0.5;
  const v = clampPan(
    { k: 0.5, tx: 99, ty: 99 },
    1000,
    800,
    2000,
    1000,
    fitK
  );
  const expected = fitView(1000, 800, 2000, 1000, fitK);
  assert(almost(v.tx, expected.tx) && almost(v.ty, expected.ty));
}

// clampPan must NOT swallow a small zoom step out of fit.
// A trackpad wheel tick is deltaY ≈ 2–5 → factor ≈ 1.005; the old 3% snap band
// reset every one of those back to fit, so trackpad zoom did nothing at all.
{
  const fitK = 0.5;
  const nudged = fitK * 1.005;
  assert(isFitScale(nudged, fitK), "still labelled Fit (cosmetic band)");
  assert(!isAtFitScale(nudged, fitK), "but not treated as exactly Fit");

  const v = clampPan({ k: nudged, tx: 0, ty: 0 }, 1000, 800, 2000, 1000, fitK);
  assert(almost(v.k, nudged), `small zoom must survive clampPan, got ${v.k}`);

  // Repeated trackpad ticks accumulate instead of snapping back each time.
  let k = fitK;
  for (let i = 0; i < 10; i++) {
    k = clampPan({ k: k * 1.005, tx: 0, ty: 0 }, 1000, 800, 2000, 1000, fitK).k;
  }
  assert(k > fitK * 1.04, `ten trackpad ticks should zoom in, got ${k / fitK}×`);
}

// Exactly-fit (and below) still snaps to the centered fit view.
{
  const fitK = 0.5;
  for (const k of [fitK, fitK * 0.5, fitK * 1.0001]) {
    const v = clampPan({ k, tx: 99, ty: 99 }, 1000, 800, 2000, 1000, fitK);
    const expected = fitView(1000, 800, 2000, 1000, fitK);
    assert(
      almost(v.k, expected.k) && almost(v.tx, expected.tx) && almost(v.ty, expected.ty),
      `k=${k} should snap to fit`
    );
  }
}

// Degenerate inputs must not produce NaN (undecodable image → naturalWidth 0).
{
  const v = clampPan({ k: 1, tx: 5, ty: 7 }, 1000, 800, 0, 0, 1);
  assert(Number.isFinite(v.k) && Number.isFinite(v.tx) && Number.isFinite(v.ty), "no NaN");
  assert(computeFitK(1000, 800, 0, 0) === 1, "zero-size frame falls back to 1");
  assert(needsAlign(0, 0, 1920, 1080), "zero-size source reports needsAlign");
}

console.log("compare-view.test.js: all ok");
