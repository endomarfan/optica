/** Format select + quality advanced UI */

import { $ } from "./util.js";
import { state } from "./state.js";

export const FORMAT_HELP = {
  auto: "Каждый файл остаётся в своём формате — как в TinyPNG.",
  jpeg: "Все в JPEG.",
  webp: "Все в WebP — обычно заметно меньше.",
  avif: "Все в AVIF — ещё плотнее, чуть дольше.",
  png: "Все в PNG.",
};

export const DEFAULT_QUALITY = "75";

export function syncFormatUi() {
  const fmtSelect = $("fmtSelect");
  const fmtHelp = $("fmtHelp");
  const qualityField = $("qualityField");
  const presetsEl = $("presets");
  const qualityInput = $("quality");
  const qualityVal = $("qualityVal");
  if (!fmtSelect) return;

  const v = fmtSelect.value;
  if (fmtHelp) fmtHelp.textContent = FORMAT_HELP[v] || "";
  if (qualityField && presetsEl) {
    const hideQuality = v === "png";
    qualityField.classList.toggle("hidden", hideQuality);
    presetsEl.classList.toggle("hidden", hideQuality);
    if (!hideQuality && qualityInput && qualityVal) {
      qualityInput.value = state.lastQuality;
      qualityVal.textContent = state.lastQuality;
      syncPresetActive();
    }
  }
}

export function syncPresetActive() {
  const qualityInput = $("quality");
  if (!qualityInput) return;
  const q = qualityInput.value;
  document.querySelectorAll(".preset").forEach((btn) => {
    btn.classList.toggle("is-active", btn.dataset.q === q);
  });
}
