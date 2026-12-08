/** File queue intake + compression orchestration */

import {
  $,
  CONCURRENCY,
  MAX_BYTES,
  MAX_FILES,
  apiFetch,
  escapeHtml,
  fmtBytes,
  isImageFile,
  setConcurrencyFromConfig,
  setProgress,
  setStatus,
} from "./util.js";
import { errorCodeFromBody, parseErrorBody } from "./errors.js";
import { state } from "./state.js";
import { DEFAULT_QUALITY, syncFormatUi, syncPresetActive } from "./format-ui.js";
import { scheduleRender, revokeItemUrls } from "./render.js";
import { maybeSetAfterUrl } from "./compare.js";

/** How long the "Готово" summary stays before the progress strip is hidden. */
const DONE_NOTICE_MS = 1400;
/** Give up on a single request after this long — a stalled one must not lock the UI. */
const REQUEST_TIMEOUT_MS = 10 * 60 * 1000;

/** Pending "Готово" cleanup; cancelled when a new run starts. */
let doneTimer = null;

export function addFiles(fileList) {
  let skippedType = 0;
  let skippedSize = 0;
  let skippedCap = 0;
  const fi = $("fileInput");

  for (const f of fileList) {
    if (!isImageFile(f)) {
      skippedType++;
      continue;
    }
    if (state.queue.length >= MAX_FILES) {
      skippedCap++;
      continue;
    }
    if (f.size > MAX_BYTES) {
      skippedSize++;
      continue;
    }
    state.queue.push({
      file: f,
      status: "pending",
      result: null,
      blobData: null,
      glitched: false,
      error: null,
      thumbUrl: URL.createObjectURL(f),
      afterUrl: null,
      showAfter: false,
    });
  }
  if (fi) fi.value = "";

  const parts = [];
  if (skippedType) parts.push(`${skippedType} неподдерживаемых`);
  if (skippedSize) parts.push(`${skippedSize} больше ${fmtBytes(MAX_BYTES)}`);
  if (skippedCap) parts.push(`${skippedCap} сверх лимита ${MAX_FILES}`);
  if (parts.length) {
    setStatus("Пропущено: " + parts.join(", "));
  }

  scheduleRender();

  if (state.queue.some((q) => q.status === "pending")) {
    runOptimize(false);
  }
}

function readRequestOptions(glitch) {
  const qualityInput = $("quality");
  const fmtSelect = $("fmtSelect");
  const optSmart = $("optSmart");
  const optLossless = $("optLossless");
  const maxEdgeInput = $("maxEdge");

  const quality = glitch
    ? "100"
    : (qualityInput && qualityInput.value) || state.lastQuality || DEFAULT_QUALITY;
  const format = (fmtSelect && fmtSelect.value) || "auto";
  const smart = !!(optSmart && optSmart.checked);
  const lossless = !!(optLossless && optLossless.checked);
  let maxEdge = "";
  if (maxEdgeInput) {
    const raw = String(maxEdgeInput.value || "").trim();
    if (raw !== "" && raw !== "0") {
      const n = parseInt(raw, 10);
      if (Number.isFinite(n) && n > 0) maxEdge = String(n);
    }
  }
  return { quality, format, smart, lossless, maxEdge, glitch: !!glitch };
}

/** Move finished items back to "pending" so they can be re-processed. */
function requeueDone() {
  state.queue.forEach((item) => {
    if (item.status !== "done") return;
    item.status = "pending";
    item.result = null;
    item.blobData = null;
    item.error = null;
    if (item.afterUrl) {
      URL.revokeObjectURL(item.afterUrl);
      item.afterUrl = null;
    }
    item.showAfter = false;
  });
}

export async function runOptimize(glitch) {
  if (state.queue.some((q) => q.status === "processing")) {
    // Do not clobber the live "n/total · file" readout with a transient notice.
    return;
  }

  // Files auto-compress on drop, so by the time Glitch is clickable everything
  // is already "done" — requeue it, otherwise the button could never do anything.
  if (glitch) requeueDone();

  const pending = state.queue.filter((q) => q.status === "pending" || q.status === "error");
  if (pending.length === 0) return;

  // A previous run may still have its "Готово" cleanup pending; it would hide
  // the progress bar 1.4 s into this run.
  if (doneTimer) {
    clearTimeout(doneTimer);
    doneTimer = null;
  }

  const opts = readRequestOptions(glitch);
  const total = pending.length;
  let finished = 0;
  let cancelled = false;

  if (state.optimizeAbort) {
    try {
      state.optimizeAbort.abort();
    } catch (_) {}
  }
  state.optimizeAbort = new AbortController();
  const signal = state.optimizeAbort.signal;

  pending.forEach((item) => {
    item.glitched = opts.glitch;
    if (item.afterUrl) {
      URL.revokeObjectURL(item.afterUrl);
      item.afterUrl = null;
    }
    item.showAfter = false;
  });

  const modeBits = [];
  if (opts.glitch) modeBits.push("GLITCH");
  if (opts.lossless) modeBits.push("lossless");
  if (opts.maxEdge) modeBits.push("edge " + opts.maxEdge);
  if (!opts.smart) modeBits.push("fast");
  const modeLabel =
    modeBits.length > 0 ? `Сжимаем · ${modeBits.join(" · ")}` : "Сжимаем…";
  // Smart is slower — hint once in status without cluttering every tick.
  const smartHint = opts.smart
    ? `<span class="spinner"></span>Умный quality · 0/${total}`
    : `<span class="spinner"></span>0/${total}`;
  setStatus(smartHint, true);
  setProgress({
    finished: 0,
    total,
    label: modeLabel,
    fileName: pending[0] ? pending[0].file.name : "",
  });

  let active = 0;
  let cursor = 0;
  /** @type {string} */
  let currentName = pending[0] ? pending[0].file.name : "";

  function refreshProgress() {
    setProgress({
      finished,
      total,
      label: modeLabel,
      fileName: finished < total ? currentName : "",
    });
    setStatus(
      `<span class="spinner"></span>${finished}/${total}` +
        (currentName && finished < total
          ? ` · ${escapeHtml(escapeShort(currentName))}`
          : ""),
      true
    );
  }

  await new Promise((resolve) => {
    const next = () => {
      if (signal.aborted) {
        cancelled = true;
        resolve();
        return;
      }
      while (active < CONCURRENCY && cursor < pending.length) {
        if (signal.aborted) break;
        const item = pending[cursor++];
        active++;
        item.status = "processing";
        currentName = item.file.name || "файл";
        refreshProgress();
        scheduleRender();
        optimizeOne(item, opts, signal).finally(() => {
          active--;
          finished++;
          if (!signal.aborted) {
            // Prefer a still-running file name for the strip.
            const running = pending.find((x) => x.status === "processing");
            currentName = running
              ? running.file.name
              : finished < total
                ? currentName
                : "";
            refreshProgress();
          }
          if (cursor >= pending.length && active === 0) resolve();
          else next();
        });
      }
    };
    next();
  });

  // Only clear the controller if it is still ours — a newer run may own it now.
  if (state.optimizeAbort && state.optimizeAbort.signal === signal) {
    state.optimizeAbort = null;
  }

  if (cancelled) {
    pending.forEach((item) => {
      if (item.status === "processing") item.status = "pending";
    });
    setProgress(null);
    setStatus("Остановлено");
    scheduleRender();
    return;
  }

  const ok = state.queue.filter((x) => x.status === "done").length;
  const err = state.queue.filter((x) => x.status === "error").length;
  setProgress({ finished: total, total, label: "Готово", fileName: "" });
  setStatus(err ? `Готово: ${ok} ок, ${err} с ошибкой` : `Готово: ${ok} файл(ов)`);
  doneTimer = setTimeout(() => {
    doneTimer = null;
    setProgress(null);
    const statusBar = $("statusBar");
    if (statusBar && statusBar.textContent.startsWith("Готово")) setStatus("");
  }, DONE_NOTICE_MS);
  scheduleRender();

  if (state.queue.some((q) => q.status === "pending")) {
    runOptimize(false);
  }
}

function escapeShort(name) {
  const s = String(name || "");
  if (s.length <= 28) return s;
  return s.slice(0, 12) + "…" + s.slice(-12);
}

function sleep(ms, signal) {
  return new Promise((resolve, reject) => {
    if (signal?.aborted) {
      reject(Object.assign(new Error("aborted"), { name: "AbortError" }));
      return;
    }
    const t = setTimeout(resolve, ms);
    if (signal) {
      const onAbort = () => {
        clearTimeout(t);
        reject(Object.assign(new Error("aborted"), { name: "AbortError" }));
      };
      signal.addEventListener("abort", onAbort, { once: true });
    }
  });
}

async function optimizeOne(item, opts, signal) {
  const maxAttempts = 3;
  try {
    for (let attempt = 1; attempt <= maxAttempts; attempt++) {
      if (signal?.aborted) {
        item.status = "pending";
        return;
      }

      const fd = new FormData();
      fd.append("file", item.file);
      fd.append("format", opts.format);
      fd.append("quality", String(opts.quality));
      fd.append("glitch", opts.glitch ? "1" : "0");
      fd.append("smart", opts.smart ? "1" : "0");
      fd.append("lossless", opts.lossless ? "1" : "0");
      if (opts.maxEdge) {
        fd.append("max_edge", opts.maxEdge);
      }

      // Bound each request: a connection that never settles would otherwise
      // leave the item "processing" forever, disabling every toolbar button.
      const reqAbort = new AbortController();
      let timedOut = false;
      const timer = setTimeout(() => {
        timedOut = true;
        reqAbort.abort();
      }, REQUEST_TIMEOUT_MS);
      const onRunAbort = () => reqAbort.abort();
      signal?.addEventListener("abort", onRunAbort, { once: true });

      let resp;
      try {
        resp = await apiFetch("/api/v1/optimizations", {
          method: "POST",
          body: fd,
          signal: reqAbort.signal,
        });
      } catch (e) {
        if (timedOut) throw new Error("Превышено время ожидания сервера");
        throw e;
      } finally {
        clearTimeout(timer);
        signal?.removeEventListener("abort", onRunAbort);
      }

      if (!resp.ok) {
        const text = await resp.text();
        const code = errorCodeFromBody(text);
        const busy = resp.status === 503 || code === "server_busy";
        if (busy && attempt < maxAttempts) {
          const ra = parseInt(resp.headers.get("Retry-After") || "", 10);
          const delayMs = Number.isFinite(ra) && ra > 0 ? ra * 1000 : 600 * attempt;
          await sleep(delayMs, signal);
          continue;
        }
        throw new Error(parseErrorBody(text));
      }

      const header = resp.headers.get("X-Optimization-Result");
      if (!header) throw new Error("Нет метаданных ответа");
      try {
        item.result = JSON.parse(header);
      } catch (_) {
        throw new Error("Повреждённые метаданные ответа");
      }
      item.blobData = await resp.arrayBuffer();
      item.status = "done";
      maybeSetAfterUrl(item);
      scheduleRender();
      return;
    }
  } catch (e) {
    if (e && (e.name === "AbortError" || signal?.aborted)) {
      item.status = "pending";
      scheduleRender();
      return;
    }
    item.status = "error";
    item.error = e.message || String(e);
  }
  scheduleRender();
}

export async function loadEngineDefaults() {
  const fmtSelect = $("fmtSelect");
  const qualityInput = $("quality");
  const qualityVal = $("qualityVal");
  const optSmart = $("optSmart");

  if (fmtSelect) fmtSelect.value = "auto";
  try {
    const resp = await apiFetch("/api/v1/config");
    if (!resp.ok) {
      syncFormatUi();
      return;
    }
    const cfg = await resp.json();
    if (cfg.max_concurrent_jobs != null) {
      setConcurrencyFromConfig(cfg.max_concurrent_jobs);
    }
    // The user may have already moved these while the request was in flight —
    // overwriting them would silently compress at a quality they did not pick.
    if (state.userTouchedSettings) {
      syncFormatUi();
      return;
    }
    if (optSmart && typeof cfg.smart === "boolean") {
      optSmart.checked = cfg.smart;
    }
    if (qualityInput && typeof cfg.quality === "number" && !Number.isNaN(cfg.quality)) {
      const q = String(Math.max(40, Math.min(100, cfg.quality | 0)));
      qualityInput.value = q;
      state.lastQuality = q;
      if (qualityVal) qualityVal.textContent = q;
      syncPresetActive();
    } else {
      state.lastQuality = DEFAULT_QUALITY;
    }
    syncFormatUi();
  } catch (_) {
    state.lastQuality = DEFAULT_QUALITY;
    syncFormatUi();
  }
}

export function reoptimize() {
  requeueDone();
  scheduleRender();
  runOptimize(false);
}

export function clearQueue() {
  // Stop any in-flight run first: its completions would otherwise create object
  // URLs on items that are no longer reachable from the queue (leak).
  if (state.optimizeAbort) {
    try {
      state.optimizeAbort.abort();
    } catch (_) {}
    state.optimizeAbort = null;
  }
  if (doneTimer) {
    clearTimeout(doneTimer);
    doneTimer = null;
  }
  state.queue.forEach(revokeItemUrls);
  state.queue = [];
  setProgress(null);
}
