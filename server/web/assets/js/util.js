/** DOM + format helpers */

export const $ = (id) => document.getElementById(id);

export const MAX_FILES = 20;
export const MAX_BYTES = 50 * 1024 * 1024;
export const AFTER_EAGER_MAX = 15 * 1024 * 1024;
/** Parallel optimize requests; keep ≤ server `max_concurrent_jobs` (default 2). */
export let CONCURRENCY = 2;

/** Apply engine limit from `/api/v1/config` (or keep current default). */
export function setConcurrencyFromConfig(maxJobs) {
  const n = Number(maxJobs);
  if (Number.isFinite(n) && n >= 1) {
    CONCURRENCY = Math.max(1, Math.floor(n));
  }
}

const TOKEN_KEY = "optica_token";

/** Token the user entered for a token-protected server (OPTICA_TOKEN). */
export function getToken() {
  try {
    return localStorage.getItem(TOKEN_KEY) || "";
  } catch (_) {
    return "";
  }
}

export function setToken(token) {
  try {
    if (token) localStorage.setItem(TOKEN_KEY, token);
    else localStorage.removeItem(TOKEN_KEY);
  } catch (_) {}
}

function authHeaders(base) {
  const headers = new Headers(base || {});
  const token = getToken();
  if (token) headers.set("Authorization", "Bearer " + token);
  return headers;
}

/**
 * fetch() that carries the saved token and, on 401, asks the user once for a
 * new one (token may have been rotated server-side), then retries once.
 * Concurrent 401s share a single prompt, so a batch cannot pop N dialogs.
 * Rejects with `AuthRequiredError` when the user cancels or the token is wrong.
 */
export class AuthRequiredError extends Error {
  constructor(message) {
    super(message);
    this.name = "AuthRequiredError";
  }
}

let promptInFlight = null;

async function askToken() {
  if (!promptInFlight) {
    promptInFlight = new Promise((resolve) => {
      const token = window.prompt(
        "Сервер защищён токеном. Введите OPTICA_TOKEN:",
        getToken()
      );
      resolve(token);
    }).finally(() => {
      promptInFlight = null;
    });
  }
  return promptInFlight;
}

export async function apiFetch(path, opts = {}) {
  let resp = await fetch(path, { ...opts, headers: authHeaders(opts.headers) });
  if (resp.status !== 401) return resp;
  const token = await askToken();
  if (token == null || !token.trim()) {
    throw new AuthRequiredError("Нужен токен доступа (OPTICA_TOKEN)");
  }
  setToken(token.trim());
  return fetch(path, { ...opts, headers: authHeaders(opts.headers) });
}

export const SVG_IMG = `<svg width="22" height="22" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="3" y="3" width="18" height="18" rx="3"/><circle cx="9" cy="9" r="1.75"/><path d="M21 15.5 16.5 11 7 20.5"/></svg>`;

export const SVG_DL = `<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M12 4v12"/><path d="m7 11 5 5 5-5"/><path d="M4 20h16"/></svg>`;

export const SVG_EYE = `<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M2 12s3.5-7 10-7 10 7 10 7-3.5 7-10 7S2 12 2 12Z"/><circle cx="12" cy="12" r="3"/></svg>`;

export function escapeHtml(s) {
  return String(s)
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    // Needed too: single quotes also terminate an HTML attribute value.
    .replace(/'/g, "&#39;");
}

export function setStatus(htmlOrText, isHtml) {
  const statusBar = $("statusBar");
  if (!statusBar) return;
  if (isHtml) statusBar.innerHTML = htmlOrText;
  else statusBar.textContent = htmlOrText;
}

/**
 * Batch progress strip under controls.
 * @param {null|{ finished: number, total: number, fileName?: string, label?: string }} p
 */
export function setProgress(p) {
  const block = $("progressBlock");
  const fill = $("progressFill");
  const count = $("progressCount");
  const label = $("progressLabel");
  const fileEl = $("progressFile");
  const bar = $("progressBar");
  if (!block) return;

  if (!p || !p.total) {
    block.classList.add("hidden");
    if (fill) fill.style.width = "0%";
    if (count) count.textContent = "0/0";
    if (fileEl) fileEl.textContent = "";
    if (bar) bar.setAttribute("aria-valuenow", "0");
    return;
  }

  block.classList.remove("hidden");
  const finished = Math.max(0, Math.min(p.total, p.finished | 0));
  const total = Math.max(1, p.total | 0);
  const pct = Math.round((finished / total) * 100);
  if (fill) fill.style.width = pct + "%";
  if (count) count.textContent = `${finished}/${total}`;
  if (label) label.textContent = p.label || "Сжимаем…";
  if (fileEl) {
    fileEl.textContent = p.fileName
      ? p.fileName
      : finished < total
        ? "…"
        : "";
  }
  if (bar) {
    bar.setAttribute("aria-valuenow", String(pct));
    bar.setAttribute("aria-valuemax", "100");
  }
}

export function mimeForFormat(fmt) {
  const f = String(fmt || "").toLowerCase();
  if (f === "webp") return "image/webp";
  if (f === "avif") return "image/avif";
  if (f === "jpeg" || f === "jpg") return "image/jpeg";
  return "image/png";
}

export function extForFormat(fmt) {
  const f = String(fmt || "").toLowerCase();
  if (f === "webp") return "webp";
  if (f === "avif") return "avif";
  if (f === "jpeg" || f === "jpg") return "jpg";
  return "png";
}

export function fmtBytes(b) {
  if (b >= 1048576) return (b / 1048576).toFixed(1) + " MB";
  if (b >= 1024) return (b / 1024).toFixed(1) + " KB";
  return b + " B";
}

export function fmtLabel(f) {
  const m = {
    png: "PNG",
    jpeg: "JPEG",
    jpg: "JPEG",
    webp: "WebP",
    avif: "AVIF",
    heic: "HEIC",
    heif: "HEIC",
  };
  return m[String(f).toLowerCase()] || String(f).toUpperCase();
}

export function isImageFile(f) {
  const t = (f.type || "").toLowerCase();
  const n = f.name.toLowerCase();
  return (
    t === "image/png" ||
    t === "image/jpeg" ||
    t === "image/webp" ||
    t === "image/avif" ||
    t === "image/heic" ||
    t === "image/heif" ||
    n.endsWith(".png") ||
    n.endsWith(".jpg") ||
    n.endsWith(".jpeg") ||
    n.endsWith(".webp") ||
    n.endsWith(".avif") ||
    n.endsWith(".heic") ||
    n.endsWith(".heif") ||
    n.endsWith(".hif")
  );
}

/** Soft suggestion when same-format barely shrinks. */
export function savingsTip(r) {
  if (!r) return null;
  const orig = String(r.original_format || "").toLowerCase();
  const out = String(r.output_format || "").toLowerCase();
  const pct = Number(r.savings_percent);
  if (orig === "png" && out === "png" && pct < 20) {
    return { text: "Фото-PNG почти не сжимается —", action: "webp" };
  }
  if (orig === "jpeg" && out === "jpeg" && pct < 5 && r.original_size > 200000) {
    return { text: "JPEG уже плотный —", action: "webp" };
  }
  return null;
}
