/**
 * E2E smoke for compare lightbox: Fit size, zoom grows box, math modules load.
 * Usage: node scripts/e2e-compare.mjs
 */
import { chromium } from "playwright";
import { readFileSync } from "fs";
import { resolve, dirname } from "path";
import { fileURLToPath } from "url";

const __dirname = dirname(fileURLToPath(import.meta.url));
const ROOT = resolve(__dirname, "..");
const BASE = process.env.OPTICA_URL || "http://127.0.0.1:8080";
// Large fixture so Fit must downscale into the pane (small fixtures stay 1:1 and look "tiny").
const FIXTURE = resolve(ROOT, "core/tests/fixtures/photo_large.png");

const results = [];
function ok(name, detail = "") {
  results.push({ name, pass: true, detail });
  console.log(`  ✓ ${name}${detail ? " — " + detail : ""}`);
}
function fail(name, detail = "") {
  results.push({ name, pass: false, detail });
  console.error(`  ✗ ${name}${detail ? " — " + detail : ""}`);
}

async function main() {
  console.log(`E2E compare @ ${BASE}`);
  console.log(`fixture: ${FIXTURE}`);

  // 1) Assets present
  for (const path of [
    "/assets/js/compare.js",
    "/assets/js/compare-view.js",
    "/assets/js/state.js",
  ]) {
    const r = await fetch(BASE + path);
    if (!r.ok) fail(`asset ${path}`, `HTTP ${r.status}`);
    else {
      const t = await r.text();
      if (path.includes("compare-view") && !t.includes("zoomToPoint"))
        fail(`asset ${path}`, "missing zoomToPoint");
      else if (path.endsWith("compare.js") && !t.includes("compare-view.js"))
        fail(`asset ${path}`, "does not import compare-view");
      else ok(`asset ${path}`, `${t.length} bytes`);
    }
  }

  // 2) Pure module unit tests already exist — run via dynamic import from served file? 
  // Run local node test instead:
  const { spawnSync } = await import("child_process");
  const ut = spawnSync("node", [resolve(ROOT, "server/web/assets/js/compare-view.test.js")], {
    encoding: "utf8",
  });
  if (ut.status === 0) ok("compare-view unit tests", ut.stdout.trim());
  else fail("compare-view unit tests", ut.stderr || ut.stdout);

  const browser = await chromium.launch({ headless: true });
  const page = await browser.newPage({ viewport: { width: 1400, height: 900 } });
  page.on("pageerror", (e) => console.error("  pageerror:", e.message));
  page.on("console", (msg) => {
    if (msg.type() === "error") console.error("  console.error:", msg.text());
  });

  try {
    await page.goto(BASE + "/", { waitUntil: "networkidle" });
    ok("load SPA", await page.title());

    // Upload fixture via file input
    const input = page.locator("#fileInput");
    await input.setInputFiles(FIXTURE);

    // Wait for optimize done
    await page.waitForSelector(".card .pill.green, .card .result-stats, [data-preview]", {
      timeout: 120000,
    });
    // Prefer preview button
    const preview = page.locator("[data-preview]").first();
    await preview.waitFor({ state: "visible", timeout: 120000 });
    ok("optimize finished", "preview button visible");

    await preview.click();
    await page.waitForSelector("#lightbox.is-open", { timeout: 10000 });
    ok("lightbox opens");

    // Wait for layout (images + fit)
    await page.waitForTimeout(500);

    const metrics = await page.evaluate(async () => {
      const stage = document.getElementById("lbStage");
      const cmp = document.getElementById("cmp");
      const vp = document.getElementById("cmpViewport");
      const label = document.getElementById("zoomLabel");
      const before = document.getElementById("cmpBefore");
      const after = document.getElementById("cmpAfter");

      // wait images
      await Promise.all(
        [before, after].map(
          (img) =>
            img.complete && img.naturalWidth
              ? Promise.resolve()
              : new Promise((res) => {
                  img.onload = () => res();
                  img.onerror = () => res();
                  setTimeout(res, 3000);
                })
        )
      );

      return {
        stage: { w: stage?.clientWidth, h: stage?.clientHeight },
        cmp: { w: cmp?.clientWidth, h: cmp?.clientHeight },
        vp: {
          w: vp?.offsetWidth,
          h: vp?.offsetHeight,
          transform: vp?.style.transform || "",
          styleW: vp?.style.width,
          styleH: vp?.style.height,
        },
        label: label?.textContent,
        nat: {
          before: [before?.naturalWidth, before?.naturalHeight],
          after: [after?.naturalWidth, after?.naturalHeight],
        },
        lbOpen: document.body.classList.contains("lb-open"),
      };
    });

    console.log("  metrics:", JSON.stringify(metrics, null, 2));

    if (metrics.cmp.w >= 400 && metrics.cmp.h >= 300)
      ok("cmp pane size", `${metrics.cmp.w}×${metrics.cmp.h}`);
    else fail("cmp pane size", `${metrics.cmp.w}×${metrics.cmp.h} (expected ≥400×300)`);

    if (metrics.vp.w >= 200 && metrics.vp.h >= 150)
      ok("viewport display size at Fit", `${metrics.vp.w}×${metrics.vp.h}`);
    else fail("viewport display size at Fit", `${metrics.vp.w}×${metrics.vp.h}`);

    // Viewport should roughly fill pane on one axis (contain)
    const fillW = metrics.vp.w / metrics.cmp.w;
    const fillH = metrics.vp.h / metrics.cmp.h;
    const fill = Math.max(fillW, fillH);
    if (fill >= 0.75)
      ok("Fit fills pane (≥75% on long side)", `fill=${fill.toFixed(2)}`);
    else
      fail(
        "Fit fills pane (≥75% on long side)",
        `fill=${fill.toFixed(2)} vp=${metrics.vp.w}×${metrics.vp.h} cmp=${metrics.cmp.w}×${metrics.cmp.h}`
      );

    if (metrics.label === "Fit" || metrics.label === "100%")
      ok("zoom label at open", metrics.label);
    else fail("zoom label at open", `got "${metrics.label}"`);

    const beforeZoom = await page.evaluate(() => {
      const vp = document.getElementById("cmpViewport");
      return { w: vp.offsetWidth, h: vp.offsetHeight, t: vp.style.transform };
    });

    // --- Zoom buttons (+ / −) ---
    await page.locator("#zoomIn").click();
    await page.waitForTimeout(120);
    await page.locator("#zoomIn").click();
    await page.waitForTimeout(120);
    const afterBtn = await page.evaluate(() => {
      const vp = document.getElementById("cmpViewport");
      return {
        w: vp.offsetWidth,
        h: vp.offsetHeight,
        label: document.getElementById("zoomLabel")?.textContent,
      };
    });
    console.log("  after zoomIn buttons:", afterBtn);
    if (afterBtn.w > beforeZoom.w * 1.2)
      ok("zoomIn buttons grow viewport", `${beforeZoom.w}→${afterBtn.w}`);
    else fail("zoomIn buttons grow viewport", `${beforeZoom.w}→${afterBtn.w}`);

    await page.locator("#zoomOut").click();
    await page.waitForTimeout(120);
    const afterOut = await page.evaluate(() => document.getElementById("cmpViewport").offsetWidth);
    if (afterOut < afterBtn.w * 0.95)
      ok("zoomOut shrinks viewport", `${afterBtn.w}→${afterOut}`);
    else fail("zoomOut shrinks viewport", `${afterBtn.w}→${afterOut}`);

    // --- Wheel zoom ---
    await page.locator("#zoomLabel").click(); // Fit
    await page.waitForTimeout(100);
    const box = await page.locator("#cmp").boundingBox();
    const cx = box.x + box.width / 2;
    const cy = box.y + box.height / 2;
    const w0 = await page.evaluate(() => document.getElementById("cmpViewport").offsetWidth);
    await page.mouse.move(cx, cy);
    await page.mouse.wheel(0, -400);
    await page.waitForTimeout(100);
    await page.mouse.wheel(0, -400);
    await page.waitForTimeout(100);
    // Trackpad-style pinch: wheel + ctrl
    await page.mouse.wheel(0, -120);
    await page.keyboard.down("Control");
    await page.mouse.wheel(0, -80);
    await page.keyboard.up("Control");
    await page.waitForTimeout(100);
    const w1 = await page.evaluate(() => document.getElementById("cmpViewport").offsetWidth);
    console.log("  wheel zoom:", w0, "→", w1);
    if (w1 > w0 * 1.05) ok("wheel/trackpad zoom grows", `${w0}→${w1}`);
    else fail("wheel/trackpad zoom grows", `${w0}→${w1}`);

    // Zoom out button / reset via label click
    await page.locator("#zoomLabel").click();
    await page.waitForTimeout(150);
    const afterReset = await page.evaluate(() => {
      const vp = document.getElementById("cmpViewport");
      const label = document.getElementById("zoomLabel");
      return { w: vp.offsetWidth, label: label?.textContent };
    });
    if (afterReset.label === "Fit")
      ok("zoom label click → Fit", `${afterReset.w}px wide`);
    else fail("zoom label click → Fit", `label=${afterReset.label}`);

    // Space hold = full "before"
    await page.locator("#cmp").focus();
    const posBeforeHold = await page.evaluate(() =>
      document.getElementById("cmpFrame")?.style.getPropertyValue("--cmp")
    );
    await page.keyboard.down("Space");
    await page.waitForTimeout(80);
    const hold = await page.evaluate(() => ({
      cmp: document.getElementById("cmpFrame")?.style.getPropertyValue("--cmp"),
      holdClass: document.getElementById("cmp")?.classList.contains("is-hold-before"),
      badge: document.querySelector(".cmp-badge-before")?.textContent,
    }));
    await page.keyboard.up("Space");
    await page.waitForTimeout(80);
    const afterHold = await page.evaluate(() =>
      document.getElementById("cmpFrame")?.style.getPropertyValue("--cmp")
    );
    if (hold.cmp === "100" && hold.holdClass && (hold.badge || "").includes("Space"))
      ok("Space hold shows before", `badge=${hold.badge}`);
    else fail("Space hold shows before", JSON.stringify(hold));
    if (String(afterHold) === String(posBeforeHold || "50") || afterHold === "50")
      ok("Space release restores slider", `${posBeforeHold} → ${afterHold}`);
    else
      fail("Space release restores slider", `${posBeforeHold} → ${afterHold}`);

    // 100% via key 1 — natural pixels (larger than Fit for big images)
    await page.locator("#cmp").focus();
    await page.keyboard.press("1");
    await page.waitForTimeout(250);
    const at100 = await page.evaluate(() => {
      const vp = document.getElementById("cmpViewport");
      const label = document.getElementById("zoomLabel");
      const before = document.getElementById("cmpBefore");
      return {
        w: vp.offsetWidth,
        h: vp.offsetHeight,
        label: label?.textContent,
        natW: before?.naturalWidth,
        natH: before?.naturalHeight,
      };
    });
    console.log("  at100:", at100);
    if (
      at100.natW &&
      Math.abs(at100.w - at100.natW) <= 2 &&
      (at100.label === "100%" || at100.label === "1:1")
    )
      ok("key 1 → ~natural pixels", `${at100.w} vs nat ${at100.natW}, ${at100.label}`);
    else
      fail(
        "key 1 → ~natural pixels",
        `w=${at100.w} nat=${at100.natW} label=${at100.label}`
      );

    // 100% display should be larger than Fit for large images
    if (at100.w > beforeZoom.w * 1.5)
      ok("100% larger than Fit", `${beforeZoom.w} → ${at100.w}`);
    else fail("100% larger than Fit", `${beforeZoom.w} → ${at100.w}`);

    await page.locator("#lbClose").click();
    // Spring close animation can take ~400–800ms
    await page.waitForFunction(
      () => {
        const lb = document.getElementById("lightbox");
        return (
          !document.body.classList.contains("lb-open") ||
          lb?.classList.contains("hidden") ||
          lb?.getAttribute("hidden") != null
        );
      },
      { timeout: 3000 }
    ).catch(() => null);
    await page.waitForTimeout(100);
    const closed = await page.evaluate(() => {
      const lb = document.getElementById("lightbox");
      return (
        !document.body.classList.contains("lb-open") ||
        lb?.classList.contains("hidden") ||
        lb?.hasAttribute("hidden")
      );
    });
    if (closed) ok("lightbox closes");
    else {
      const snap = await page.evaluate(() => ({
        body: document.body.className,
        lbClass: document.getElementById("lightbox")?.className,
        hidden: document.getElementById("lightbox")?.hidden,
      }));
      fail("lightbox closes", JSON.stringify(snap));
    }
  } finally {
    await browser.close();
  }

  const failed = results.filter((r) => !r.pass);
  console.log("\n---");
  console.log(`${results.length - failed.length}/${results.length} passed`);
  if (failed.length) {
    console.error("FAILED:", failed.map((f) => f.name).join(", "));
    process.exit(1);
  }
  console.log("ALL E2E CHECKS PASSED");
}

main().catch((e) => {
  console.error(e);
  process.exit(1);
});
