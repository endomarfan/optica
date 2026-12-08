/**
 * Minimal ZIP (STORE) + single-file download.
 *
 * No ZIP64: sizes and offsets are 32-bit, so a total archive above 4 GiB would
 * wrap silently. The SPA caps the queue at MAX_FILES × MAX_BYTES, which stays
 * under that bound.
 */

import { extForFormat, mimeForFormat, setStatus } from "./util.js";
import { state } from "./state.js";

export function downloadOne(idx) {
  const q = state.queue[idx];
  if (!q || q.status !== "done" || !q.blobData) return;
  const mime = mimeForFormat(q.result.output_format);
  const ext = extForFormat(q.result.output_format);
  const blob = new Blob([q.blobData], { type: mime });
  const a = document.createElement("a");
  a.href = URL.createObjectURL(blob);
  a.download = q.file.name.replace(/\.[^.]+$/, "") + "." + ext;
  a.click();
  setTimeout(() => URL.revokeObjectURL(a.href), 2000);
}

function crc32(buf) {
  let c = ~0;
  const table =
    crc32.table ||
    (crc32.table = (() => {
      const t = new Uint32Array(256);
      for (let n = 0; n < 256; n++) {
        let x = n;
        for (let k = 0; k < 8; k++) x = x & 1 ? 0xedb88320 ^ (x >>> 1) : x >>> 1;
        t[n] = x;
      }
      return t;
    })());
  const u8 = buf instanceof Uint8Array ? buf : new Uint8Array(buf);
  for (let i = 0; i < u8.length; i++) c = table[(c ^ u8[i]) & 0xff] ^ (c >>> 8);
  return ~c >>> 0;
}

function u16(n) {
  const b = new Uint8Array(2);
  b[0] = n & 0xff;
  b[1] = (n >>> 8) & 0xff;
  return b;
}

function u32(n) {
  const b = new Uint8Array(4);
  b[0] = n & 0xff;
  b[1] = (n >>> 8) & 0xff;
  b[2] = (n >>> 16) & 0xff;
  b[3] = (n >>> 24) & 0xff;
  return b;
}

function encodeUtf8(str) {
  return new TextEncoder().encode(str);
}

function zipEntryName(item, used) {
  const base =
    (item.file.name.split(/[/\\]/).pop() || "image").replace(/^\.+/, "") || "image";
  const stem = base.replace(/\.[^.]+$/, "") || "image";
  const ext = extForFormat(item.result.output_format);
  let name = `${stem}.${ext}`;
  let i = 1;
  // Case-insensitive: "Shot.webp" and "shot.webp" collide on Windows/macOS,
  // where the second entry would silently overwrite the first on extract.
  while (used.has(name.toLowerCase())) {
    name = `${stem} (${i}).${ext}`;
    i++;
  }
  used.add(name.toLowerCase());
  return name;
}

function buildZip(entries) {
  const parts = [];
  const central = [];
  let offset = 0;
  const now = new Date();
  const dosTime =
    ((now.getHours() & 0x1f) << 11) |
    ((now.getMinutes() & 0x3f) << 5) |
    (Math.floor(now.getSeconds() / 2) & 0x1f);
  const dosDate =
    (((now.getFullYear() - 1980) & 0x7f) << 9) |
    (((now.getMonth() + 1) & 0xf) << 5) |
    (now.getDate() & 0x1f);

  for (const ent of entries) {
    const nameBytes = encodeUtf8(ent.name);
    const data = ent.data instanceof Uint8Array ? ent.data : new Uint8Array(ent.data);
    const crc = crc32(data);
    const local = [
      u32(0x04034b50),
      u16(20),
      u16(0x0800),
      u16(0),
      u16(dosTime),
      u16(dosDate),
      u32(crc),
      u32(data.length),
      u32(data.length),
      u16(nameBytes.length),
      u16(0),
      nameBytes,
      data,
    ];
    const localSize = 30 + nameBytes.length + data.length;
    for (const p of local) parts.push(p);

    const cen = [
      u32(0x02014b50),
      u16(20),
      u16(20),
      u16(0x0800),
      u16(0),
      u16(dosTime),
      u16(dosDate),
      u32(crc),
      u32(data.length),
      u32(data.length),
      u16(nameBytes.length),
      u16(0),
      u16(0),
      u16(0),
      u16(0),
      u32(0),
      u32(offset),
      nameBytes,
    ];
    for (const p of cen) central.push(p);
    offset += localSize;
  }

  const centralSize = central.reduce((s, p) => s + p.length, 0);
  const end = [
    u32(0x06054b50),
    u16(0),
    u16(0),
    u16(entries.length),
    u16(entries.length),
    u32(centralSize),
    u32(offset),
    u16(0),
  ];

  // Return the parts, not one concatenated buffer: Blob() stitches them without
  // a second full-size copy (20 × 50 MB would otherwise peak at ~2 GB).
  return [...parts, ...central, ...end];
}

function localZipName() {
  const d = new Date();
  const pad = (n) => String(n).padStart(2, "0");
  return `optica-${d.getFullYear()}${pad(d.getMonth() + 1)}${pad(d.getDate())}-${pad(d.getHours())}${pad(d.getMinutes())}.zip`;
}

function isMobile() {
  return (
    /iPhone|iPad|iPod|Android/i.test(navigator.userAgent) ||
    window.matchMedia("(max-width: 767px)").matches
  );
}

export function downloadZip() {
  const done = state.queue.filter((q) => q.status === "done" && q.blobData);
  if (!done.length) return;

  try {
    const used = new Set();
    const entries = done.map((item) => ({
      name: zipEntryName(item, used),
      data: item.blobData,
    }));
    const blob = new Blob(buildZip(entries), { type: "application/zip" });
    const a = document.createElement("a");
    a.href = URL.createObjectURL(blob);
    a.download = localZipName();
    a.click();
    setTimeout(() => URL.revokeObjectURL(a.href), 4000);
    setStatus(`ZIP: ${done.length} файл(ов)`);
  } catch (e) {
    if (isMobile()) {
      setStatus("Не удалось собрать ZIP. Скачайте файлы по одному.");
    } else {
      setStatus("ZIP не удался — скачиваю по одному…");
      done.forEach((item, n) => {
        const idx = state.queue.indexOf(item);
        setTimeout(() => downloadOne(idx), n * 150);
      });
    }
  }
}
