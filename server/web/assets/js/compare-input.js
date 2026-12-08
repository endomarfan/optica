/**
 * Compare lightbox pointer / keyboard / zoom wiring.
 * Created via createCompareInput(api) to avoid circular imports with compare.js.
 */

export function createCompareInput(api) {
  const {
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
  } = api;

  let holdAbort = null;

  function pointerDistance(a, b) {
    return Math.hypot(a.clientX - b.clientX, a.clientY - b.clientY);
  }

  function pointerMid(a, b) {
    return { x: (a.clientX + b.clientX) / 2, y: (a.clientY + b.clientY) / 2 };
  }

  function setupHoldBeforeKeys() {
    if (holdAbort) holdAbort.abort();
    holdAbort = new AbortController();
    const { signal } = holdAbort;

    // Space must keep activating whatever has focus (close, zoom, download) —
    // only steal it when focus is on the compare surface / page background.
    const isTypingTarget = (t) =>
      t &&
      (t.tagName === "INPUT" ||
        t.tagName === "TEXTAREA" ||
        t.tagName === "SELECT" ||
        t.tagName === "BUTTON" ||
        t.tagName === "A" ||
        t.tagName === "SUMMARY" ||
        t.getAttribute?.("role") === "button" ||
        t.isContentEditable);

    document.addEventListener(
      "keydown",
      (e) => {
        if (e.code !== "Space" && e.key !== " ") return;
        if (state.lightboxIdx == null && !state.lbOpen) return;
        if (isTypingTarget(e.target)) return;
        e.preventDefault();
        if (e.repeat) return;
        setHoldBefore(true);
      },
      { signal }
    );
    document.addEventListener(
      "keyup",
      (e) => {
        if (e.code !== "Space" && e.key !== " ") return;
        if (!state.holdBefore) return;
        // Always release (focus may have moved while Space was held), but only
        // swallow the key when it is not activating a control.
        if (!isTypingTarget(e.target)) e.preventDefault();
        setHoldBefore(false);
      },
      { signal }
    );
    window.addEventListener(
      "blur",
      () => {
        if (state.holdBefore) setHoldBefore(false);
      },
      { signal }
    );
  }

  function setupCompareDrag() {
    const cmp = $("cmp");
    const frame = $("cmpFrame");
    const handle = $("cmpHandle");
    if (!cmp || !frame) return;

    let pinch = null;
    let panStartX = 0;
    let panStartY = 0;
    let panOriginX = 0;
    let panOriginY = 0;
    const pointers = new Map();

    function isOnHandle(target) {
      return !!(handle && target && (target === handle || handle.contains(target)));
    }

    function isTouchLike(e) {
      return e.pointerType === "touch" || e.pointerType === "pen";
    }

    function beginPinch() {
      const pts = [...pointers.values()];
      if (pts.length < 2) {
        pinch = null;
        return;
      }
      const mid = pointerMid(pts[0], pts[1]);
      pinch = {
        dist: Math.max(1, pointerDistance(pts[0], pts[1])),
        k: state.k,
        tx: state.tx,
        ty: state.ty,
        midX: mid.x,
        midY: mid.y,
      };
      state.dragMode = "pinch";
      state.cmpDragging = false;
      cmp.classList.remove("is-compare", "is-panning");
    }

    function updatePinch() {
      if (!pinch || pointers.size < 2 || state.natW < 1) return;
      const pts = [...pointers.values()];
      const dist = Math.max(1, pointerDistance(pts[0], pts[1]));
      const mid = pointerMid(pts[0], pts[1]);
      const nextK = pinch.k * (dist / pinch.dist);
      const { x: ox, y: oy } = localXY(pinch.midX, pinch.midY);
      const { x, y } = localXY(mid.x, mid.y);
      const p = readPane();
      setView(
        scaleAboutPoint(
          { k: pinch.k, tx: pinch.tx, ty: pinch.ty },
          ox,
          oy,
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

    cmp.addEventListener("pointerdown", (e) => {
      if (e.button != null && e.button !== 0) return;
      if (!state.lbOpen && state.lightboxIdx == null) return;

      pointers.set(e.pointerId, {
        clientX: e.clientX,
        clientY: e.clientY,
        pointerId: e.pointerId,
      });
      try {
        cmp.setPointerCapture(e.pointerId);
      } catch (_) {}

      if (pointers.size >= 2) {
        beginPinch();
        e.preventDefault();
        return;
      }

      const onHandle = isOnHandle(e.target);
      const useCompare = onHandle || isFitScale(state.k, state.fitK);

      if (useCompare) {
        state.dragMode = "compare";
        state.cmpDragging = true;
        cmp.classList.add("is-compare");
        cmp.classList.remove("is-panning");
        setComparePos(clientXToComparePct(e.clientX));
      } else {
        state.dragMode = "pan";
        state.cmpDragging = true;
        cmp.classList.add("is-panning");
        cmp.classList.remove("is-compare");
        panStartX = e.clientX;
        panStartY = e.clientY;
        panOriginX = state.tx;
        panOriginY = state.ty;
      }
      e.preventDefault();
    });

    cmp.addEventListener("pointermove", (e) => {
      if (pointers.has(e.pointerId)) {
        pointers.set(e.pointerId, {
          clientX: e.clientX,
          clientY: e.clientY,
          pointerId: e.pointerId,
        });
      }

      if (state.dragMode === "pinch" || pointers.size >= 2) {
        if (pointers.size >= 2) {
          if (!pinch) beginPinch();
          updatePinch();
        }
        e.preventDefault();
        return;
      }

      if (!state.cmpDragging) return;

      if (state.dragMode === "compare") {
        setComparePos(clientXToComparePct(e.clientX));
      } else if (state.dragMode === "pan") {
        const p = readPane();
        setView(
          clampPan(
            {
              k: state.k,
              tx: panOriginX + (e.clientX - panStartX) / p.sx,
              ty: panOriginY + (e.clientY - panStartY) / p.sy,
            },
            p.w,
            p.h,
            state.natW,
            state.natH,
            state.fitK
          )
        );
      }
      e.preventDefault();
    });

    function endDrag(e) {
      if (e && e.pointerId != null) {
        pointers.delete(e.pointerId);
        try {
          cmp.releasePointerCapture(e.pointerId);
        } catch (_) {}
      }

      if (pointers.size >= 2) {
        beginPinch();
        return;
      }

      if (pointers.size === 1) {
        const rem = [...pointers.values()][0];
        pinch = null;
        state.dragMode = isFitScale(state.k, state.fitK) ? "compare" : "pan";
        state.cmpDragging = true;
        panStartX = rem.clientX;
        panStartY = rem.clientY;
        panOriginX = state.tx;
        panOriginY = state.ty;
        cmp.classList.toggle("is-panning", state.dragMode === "pan");
        cmp.classList.toggle("is-compare", state.dragMode === "compare");
        return;
      }

      pinch = null;
      state.cmpDragging = false;
      state.dragMode = null;
      cmp.classList.remove("is-compare", "is-panning");
    }

    cmp.addEventListener("pointerup", endDrag);
    cmp.addEventListener("pointercancel", endDrag);
    cmp.addEventListener("lostpointercapture", (e) => {
      pointers.delete(e.pointerId);
    });

    cmp.addEventListener(
      "wheel",
      (e) => {
        if (!state.lbOpen && state.lightboxIdx == null) return;
        e.preventDefault();
        let dy = e.deltaY;
        if (e.deltaMode === 1) dy *= 16;
        if (e.deltaMode === 2) dy *= 48;
        const intensity = e.ctrlKey ? 0.012 : 0.0022;
        const factor = Math.exp(-dy * intensity);
        const stepped = Math.min(1.35, Math.max(1 / 1.35, factor));
        if (Math.abs(stepped - 1) < 0.002) return;
        zoomBy(stepped, e.clientX, e.clientY);
      },
      { passive: false }
    );

    cmp.addEventListener("dblclick", (e) => {
      if (isTouchLike(e)) return;
      e.preventDefault();
      if (!isFitScale(state.k, state.fitK)) resetView();
      else zoomAtClient(e.clientX, e.clientY, 1);
    });

    cmp.addEventListener("keydown", (e) => {
      if (e.key === "ArrowLeft") {
        e.preventDefault();
        if (!state.holdBefore) setComparePos(state.cmpPos - 2);
      } else if (e.key === "ArrowRight") {
        e.preventDefault();
        if (!state.holdBefore) setComparePos(state.cmpPos + 2);
      } else if (e.key === "Home") {
        e.preventDefault();
        if (!state.holdBefore) setComparePos(0);
      } else if (e.key === "End") {
        e.preventDefault();
        if (!state.holdBefore) setComparePos(100);
      } else if (e.key === "+" || e.key === "=") {
        e.preventDefault();
        zoomBy(1.2);
      } else if (e.key === "-" || e.key === "_") {
        e.preventDefault();
        zoomBy(1 / 1.2);
      } else if (e.key === "0" || e.key === "f" || e.key === "F") {
        e.preventDefault();
        resetView();
      } else if (e.key === "1") {
        e.preventDefault();
        zoomAtClient(null, null, 1);
      }
    });

    setupHoldBeforeKeys();
  }

  function setupZoomButtons() {
    const zin = $("zoomIn");
    const zout = $("zoomOut");
    const zlab = $("zoomLabel");
    const bind = (el, fn) => {
      if (!el) return;
      const run = (e) => {
        e.preventDefault();
        e.stopPropagation();
        fn(e);
      };
      el.addEventListener("click", run);
      el.addEventListener("pointerup", (e) => {
        if (e.pointerType === "touch" || e.pointerType === "pen") run(e);
      });
    };
    bind(zin, () => zoomBy(1.25));
    bind(zout, () => zoomBy(1 / 1.25));
    bind(zlab, (e) => {
      if (e.shiftKey) zoomAtClient(null, null, 1);
      else resetView();
    });
  }

  return { setupCompareDrag, setupZoomButtons };
}
