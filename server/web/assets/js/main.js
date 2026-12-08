/** Optica SPA entry — wire DOM events */

import { $, setStatus } from "./util.js";
import { state } from "./state.js";
import { syncFormatUi, syncPresetActive } from "./format-ui.js";
import { scheduleRender, render } from "./render.js";
import {
  addFiles,
  runOptimize,
  loadEngineDefaults,
  reoptimize,
  clearQueue,
} from "./optimize.js";
import { downloadOne, downloadZip } from "./zip.js";
import {
  closeLightbox,
  setupCompareDrag,
  setupZoomButtons,
} from "./compare.js";

const qualityInput = $("quality");
const qualityVal = $("qualityVal");
const fmtSelect = $("fmtSelect");
const dz = $("dz");
const fi = $("fileInput");

/** Mark settings as user-owned so a late /api/v1/config cannot overwrite them. */
const markTouched = () => {
  state.userTouchedSettings = true;
};

if (qualityInput) {
  qualityInput.addEventListener("input", () => {
    markTouched();
    state.lastQuality = qualityInput.value;
    if (qualityVal) qualityVal.textContent = qualityInput.value;
  });
  qualityInput.addEventListener("change", () => {
    markTouched();
    state.lastQuality = qualityInput.value;
    if (qualityVal) qualityVal.textContent = qualityInput.value;
    syncPresetActive();
  });
}

if (fmtSelect) fmtSelect.addEventListener("change", syncFormatUi);
$("optSmart")?.addEventListener("change", markTouched);
$("optLossless")?.addEventListener("change", markTouched);

document.querySelectorAll(".preset").forEach((btn) => {
  btn.addEventListener("click", () => {
    if (!qualityInput) return;
    markTouched();
    qualityInput.value = btn.dataset.q;
    state.lastQuality = btn.dataset.q;
    if (qualityVal) qualityVal.textContent = btn.dataset.q;
    syncPresetActive();
  });
});

// A file dropped outside the drop zone would otherwise navigate the tab to that
// file and destroy the in-memory queue (results live only in item.blobData).
// Swallow stray drags everywhere, and route stray drops back into the queue.
["dragenter", "dragover"].forEach((type) =>
  window.addEventListener(type, (ev) => ev.preventDefault())
);
window.addEventListener("drop", (ev) => {
  ev.preventDefault();
  if (dz && ev.target instanceof Node && dz.contains(ev.target)) return; // handled by dz
  const files = ev.dataTransfer && ev.dataTransfer.files;
  if (files && files.length) addFiles(files);
});

if (dz && fi) {
  dz.addEventListener("click", () => fi.click());
  dz.addEventListener("keydown", (e) => {
    if (e.key === "Enter" || e.key === " ") {
      e.preventDefault();
      fi.click();
    }
  });
  fi.addEventListener("change", (e) => addFiles(e.target.files));

  ["dragenter", "dragover"].forEach((e) =>
    dz.addEventListener(e, (ev) => {
      ev.preventDefault();
      dz.classList.add("drag");
    })
  );
  ["dragleave", "drop"].forEach((e) =>
    dz.addEventListener(e, (ev) => {
      ev.preventDefault();
      dz.classList.remove("drag");
    })
  );
  dz.addEventListener("drop", (e) => addFiles(e.dataTransfer.files));
}

$("btnClear")?.addEventListener("click", () => {
  if (state.lightboxIdx != null) closeLightbox();
  clearQueue();
  $("summary")?.classList.add("hidden");
  setStatus("");
  scheduleRender();
});

$("btnOptimize")?.addEventListener("click", () => runOptimize(false));
$("btnGlitch")?.addEventListener("click", () => runOptimize(true));
$("btnCancel")?.addEventListener("click", () => {
  const ab = state.optimizeAbort;
  if (ab) {
    try {
      ab.abort();
    } catch (_) {}
  }
});
$("btnDownloadAll")?.addEventListener("click", downloadZip);
$("btnReoptimize")?.addEventListener("click", reoptimize);
$("stickyOptimize")?.addEventListener("click", () => runOptimize(false));
$("stickyZip")?.addEventListener("click", downloadZip);

document.addEventListener("paste", (e) => {
  const cd = e.clipboardData;
  if (!cd) return;
  const files = [];
  for (const item of cd.items || []) {
    if (item.kind === "file" && item.type && item.type.startsWith("image/")) {
      const f = item.getAsFile();
      if (f) {
        const ext =
          item.type === "image/png"
            ? "png"
            : item.type === "image/webp"
              ? "webp"
              : "jpg";
        const named =
          f.name && f.name !== "image.png" && f.name !== "image"
            ? f
            : new File([f], `paste-${Date.now()}.${ext}`, { type: f.type });
        files.push(named);
      }
    }
  }
  if (files.length) {
    e.preventDefault();
    addFiles(files);
    setStatus(`Вставлено: ${files.length}`);
  }
});

$("lbClose")?.addEventListener("click", closeLightbox);
$("lbBackdrop")?.addEventListener("click", closeLightbox);
$("lbDl")?.addEventListener("click", () => {
  if (state.lightboxIdx != null) downloadOne(state.lightboxIdx);
});

setupCompareDrag();
setupZoomButtons();

document.addEventListener("keydown", (e) => {
  if (e.key === "Escape" && (state.lightboxIdx != null || state.lbOpen)) {
    e.preventDefault();
    closeLightbox();
    return;
  }
  if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) {
    e.preventDefault();
    if ($("btnOptimize") && !$("btnOptimize").disabled) runOptimize(false);
  }
});

try {
  window
    .matchMedia("(prefers-reduced-motion: reduce)")
    .addEventListener("change", (e) => {
      state.prefersReducedMotion = e.matches;
    });
} catch (_) {}

if (qualityInput) state.lastQuality = qualityInput.value;
syncFormatUi();
syncPresetActive();
loadEngineDefaults().finally(() => {
  render();
});
