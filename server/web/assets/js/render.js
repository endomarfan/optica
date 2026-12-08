/** Queue card list + toolbar button state */

import {
  $,
  SVG_DL,
  SVG_EYE,
  SVG_IMG,
  escapeHtml,
  fmtBytes,
  fmtLabel,
  savingsTip,
} from "./util.js";
import { state } from "./state.js";
import { closeLightbox, openCompare } from "./compare.js";
import { downloadOne } from "./zip.js";
import { syncFormatUi } from "./format-ui.js";
import { runOptimize } from "./optimize.js";

export function scheduleRender() {
  if (state.renderScheduled) return;
  state.renderScheduled = true;
  requestAnimationFrame(() => {
    state.renderScheduled = false;
    render();
  });
}

export function revokeItemUrls(item) {
  if (item.thumbUrl) {
    URL.revokeObjectURL(item.thumbUrl);
    item.thumbUrl = null;
  }
  if (item.afterUrl) {
    URL.revokeObjectURL(item.afterUrl);
    item.afterUrl = null;
  }
}

export function render() {
  const queue = state.queue;
  const has = queue.length > 0;
  document.body.classList.toggle("has-files", has);

  const busy = queue.some((q) => q.status === "processing");
  const pending = queue.filter((q) => q.status === "pending" || q.status === "error");
  const done = queue.filter((q) => q.status === "done");
  const ok = done.length;
  const settled = has && !busy && pending.length === 0;

  const dz = $("dz");
  if (dz) dz.classList.toggle("dropzone--compact", has);
  if ($("dzBig")) $("dzBig").textContent = has ? "Добавить ещё" : "Перетащите фото сюда";
  if ($("dzInfo")) {
    $("dzInfo").textContent = has
      ? "PNG · JPEG · WebP · AVIF · HEIC"
      : "или нажмите · PNG · JPEG · WebP · AVIF · HEIC";
  }

  if ($("btnCancel")) {
    $("btnCancel").classList.toggle("hidden", !busy);
  }

  if ($("btnOptimize")) {
    $("btnOptimize").disabled = !has || busy || pending.length === 0;
  }
  if ($("btnClear")) $("btnClear").disabled = !has || busy;
  if ($("btnDownloadAll")) {
    $("btnDownloadAll").disabled = ok === 0 || busy;
    $("btnDownloadAll").classList.toggle("hidden", ok === 0);
  }
  if ($("btnGlitch")) {
    // Files auto-compress on drop, so `pending` is empty by the time the user
    // can click anything — Glitch re-runs finished items instead.
    $("btnGlitch").disabled = !has || busy || (pending.length === 0 && ok === 0);
  }
  if ($("btnReoptimize")) {
    $("btnReoptimize").disabled = !has || busy || ok === 0;
  }

  if (settled && ok > 0) {
    $("btnDownloadAll")?.classList.add("btn-primary");
    $("btnDownloadAll")?.classList.remove("btn-outline");
    $("btnOptimize")?.classList.add("btn-outline");
    $("btnOptimize")?.classList.remove("btn-primary");
  } else {
    $("btnOptimize")?.classList.add("btn-primary");
    $("btnOptimize")?.classList.remove("btn-outline");
    $("btnDownloadAll")?.classList.add("btn-outline");
    $("btnDownloadAll")?.classList.remove("btn-primary");
  }

  if ($("stickyOptimize") && $("btnOptimize")) {
    $("stickyOptimize").disabled = $("btnOptimize").disabled;
  }
  if ($("stickyZip") && $("btnDownloadAll")) {
    $("stickyZip").disabled = $("btnDownloadAll").disabled;
    $("stickyZip").classList.toggle("hidden", ok === 0);
  }

  $("empty")?.classList.toggle("hidden", has);
  const sheetHead = $("sheetHead");
  if (sheetHead) sheetHead.classList.toggle("hidden", !has);

  const fc = $("files");
  if (!fc) return;
  fc.innerHTML = "";

  let totOrig = 0;
  let totOpt = 0;

  queue.forEach((q, idx) => {
    const div = document.createElement("div");
    div.className = "card";

    const thumb = q.thumbUrl
      ? `<img src="${q.thumbUrl}" alt="" loading="lazy">`
      : SVG_IMG;

    let info = `<div class="name">${escapeHtml(q.file.name)}${
      q.glitched ? ' <span class="glitch-badge">GLITCH</span>' : ""
    }</div>`;

    if (q.status === "pending") {
      info += `<div class="meta">${fmtBytes(q.file.size)} — ожидание</div>`;
    } else if (q.status === "processing") {
      info += `<div class="meta"><span class="spinner"></span>сжимаем…</div>`;
    } else if (q.status === "done") {
      const r = q.result;
      totOrig += r.original_size;
      totOpt += r.optimized_size;
      // Escaped even though the values come from our own response header —
      // nothing that reaches innerHTML should depend on that staying true.
      info += `<div class="meta">${fmtBytes(r.original_size)} → <b>${fmtBytes(
        r.optimized_size
      )}</b> · ${escapeHtml(r.duration_ms)} ms</div>`;
      info += `<div class="meta-row"><span class="tag">${escapeHtml(
        fmtLabel(r.original_format)
      )} → ${escapeHtml(fmtLabel(r.output_format))}</span></div>`;
      const tip = savingsTip(r);
      if (tip) {
        info += `<div class="tip">${escapeHtml(tip.text)}`;
        if (tip.action === "webp") {
          info += ` <button type="button" class="tip-btn" data-to-webp="${idx}">в WebP</button>`;
        }
        info += `</div>`;
      }
    } else if (q.status === "error") {
      info += `<div class="meta" style="color:var(--danger)">${escapeHtml(
        q.error || "Ошибка"
      )}</div>`;
    }

    let action = "";
    if (q.status === "done") {
      const pct = Number(q.result.savings_percent).toFixed(1);
      action = `<div class="result-stats">
          <span class="pill ${q.glitched ? "glitch-pill" : "green"}">−${pct}%</span>
          <button type="button" class="dl" data-preview="${idx}">${SVG_EYE} Превью</button>
          <button type="button" class="dl" data-dl="${idx}">${SVG_DL} Скачать</button>
        </div>`;
    } else if (q.status === "error") {
      action = '<span class="pill red">Ошибка</span>';
    }

    div.innerHTML = `<div class="row">
        <div class="thumb">${thumb}</div>
        <div class="info">${info}</div>
        <div class="action">${action}</div>
      </div>`;
    fc.appendChild(div);
  });

  // Browsers other than Safari cannot decode HEIC, so the original-file thumb
  // renders as a broken image. Fall back to the generic picture glyph.
  fc.querySelectorAll(".thumb img").forEach((img) => {
    img.addEventListener(
      "error",
      () => {
        const holder = img.parentElement;
        if (holder) holder.innerHTML = SVG_IMG;
      },
      { once: true }
    );
  });

  fc.querySelectorAll("[data-dl]").forEach((btn) => {
    btn.addEventListener("click", () => downloadOne(Number(btn.getAttribute("data-dl"))));
  });
  fc.querySelectorAll("[data-preview]").forEach((btn) => {
    btn.addEventListener("click", () => openCompare(Number(btn.getAttribute("data-preview"))));
  });
  fc.querySelectorAll("[data-to-webp]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const idx = Number(btn.getAttribute("data-to-webp"));
      const item = state.queue[idx];
      if (!item || item.status !== "done") return;
      if (item.afterUrl) {
        URL.revokeObjectURL(item.afterUrl);
        item.afterUrl = null;
      }
      item.status = "pending";
      item.result = null;
      item.blobData = null;
      item.error = null;
      item.showAfter = false;
      const fmtSelect = $("fmtSelect");
      if (fmtSelect) fmtSelect.value = "webp";
      syncFormatUi();
      scheduleRender();
      runOptimize(false);
    });
  });

  if (ok > 0) {
    $("summary")?.classList.remove("hidden");
    if ($("sFiles")) $("sFiles").textContent = String(ok);
    if ($("sOrig")) $("sOrig").textContent = fmtBytes(totOrig);
    if ($("sOpt")) $("sOpt").textContent = fmtBytes(totOpt);
    if ($("sSaved")) {
      $("sSaved").textContent =
        totOrig > 0 ? (((totOrig - totOpt) / totOrig) * 100).toFixed(1) + "%" : "0%";
    }
  } else {
    $("summary")?.classList.add("hidden");
  }

  if (
    state.lightboxIdx != null &&
    (!state.queue[state.lightboxIdx] || state.queue[state.lightboxIdx].status !== "done")
  ) {
    closeLightbox();
  }
}
