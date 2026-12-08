/** API error messages (RU) */

const ERROR_RU = {
  missing_file: "Файл не передан",
  invalid_image: "Файл слишком мал или не является изображением",
  invalid_format: "Неподдерживаемый формат вывода",
  invalid_quality: "Качество должно быть числом 0–100",
  invalid_max_edge: "Max edge — целое число пикселей (0 = выкл.)",
  invalid_hdr: "Некорректный режим HDR",
  too_many_files: "Слишком много файлов за раз",
  unsupported_format: "Формат файла не поддерживается",
  decode_failed: "Не удалось прочитать изображение",
  optimization_failed: "Сжатие не удалось",
  server_busy: "Сервер занят, подождите…",
  internal_error: "Внутренняя ошибка сервера",
};

/** Extract machine code from JSON error body, if present. */
export function errorCodeFromBody(text) {
  try {
    const j = JSON.parse(text);
    if (j && j.error && typeof j.error.code === "string") return j.error.code;
  } catch (_) {}
  return null;
}

export function parseErrorBody(text) {
  try {
    const j = JSON.parse(text);
    if (j && j.error) {
      if (typeof j.error === "string") return j.error;
      const code = j.error.code;
      if (code && ERROR_RU[code]) return ERROR_RU[code];
      if (j.error.message) return j.error.message;
    }
    return text || "Ошибка запроса";
  } catch {
    return text || "Ошибка запроса";
  }
}
