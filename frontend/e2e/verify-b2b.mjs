import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import http from "node:http";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import zlib from "node:zlib";
import { chromium } from "playwright-core";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = path.resolve(__dirname, "../..");
const FRONTEND_DIR = path.join(REPO_ROOT, "frontend");
const SCREENSHOTS_DIR = path.join(REPO_ROOT, "docs", "design", "screenshots", "lot-b2b");
const STRICT_CSP =
  "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self'; img-src 'self' blob: data:; font-src 'self'; connect-src 'self'; object-src 'none'; base-uri 'self'; form-action 'self'; frame-ancestors 'none'";

const MIME_TYPES = {
  ".html": "text/html; charset=utf-8",
  ".js": "application/javascript; charset=utf-8",
  ".css": "text/css; charset=utf-8",
  ".wasm": "application/wasm",
  ".woff2": "font/woff2",
  ".svg": "image/svg+xml",
  ".png": "image/png",
};

function resolveChromeExecutable() {
  const candidates = [
    process.env.PLAYWRIGHT_CHROME_PATH,
    "/usr/bin/google-chrome",
    "/usr/bin/chromium",
    "/usr/bin/chromium-browser",
  ].filter(Boolean);
  for (const candidate of candidates) {
    if (fs.existsSync(candidate)) return candidate;
  }
  return undefined;
}

function startStaticServer(distDir) {
  return new Promise((resolve, reject) => {
    const server = http.createServer((req, res) => {
      const reqUrl = new URL(req.url || "/", "http://127.0.0.1");
      let rel = decodeURIComponent(reqUrl.pathname);
      if (rel === "/") rel = "/index.html";

      let target = path.join(distDir, rel);
      if (!target.startsWith(distDir) || !fs.existsSync(target) || fs.statSync(target).isDirectory()) {
        if (path.extname(rel)) {
          res.writeHead(404, { "Content-Type": "text/plain; charset=utf-8" });
          res.end("Not found");
          return;
        }
        target = path.join(distDir, "index.html");
      }

      const ext = path.extname(target).toLowerCase();
      res.writeHead(200, {
        "Content-Type": MIME_TYPES[ext] || "application/octet-stream",
        "Content-Security-Policy": STRICT_CSP,
        "X-Content-Type-Options": "nosniff",
        "Cache-Control": "no-cache",
      });
      fs.createReadStream(target).pipe(res);
    });
    server.on("error", reject);
    server.listen(0, "127.0.0.1", () => {
      const addr = server.address();
      if (!addr || typeof addr === "string") {
        reject(new Error("Port éphémère invalide"));
        return;
      }
      resolve({ server, baseUrl: `http://127.0.0.1:${addr.port}` });
    });
  });
}

function measureWasmProjection(distDir) {
  const files = fs.readdirSync(distDir);
  let wasmRaw = 0;
  let wasmGzip = 0;
  let wasmBrotli = 0;
  let cssRaw = 0;
  let cssGzip = 0;
  let cssBrotli = 0;
  for (const name of files) {
    const full = path.join(distDir, name);
    if (name.endsWith(".wasm")) {
      const buf = fs.readFileSync(full);
      wasmRaw += buf.length;
      wasmGzip += zlib.gzipSync(buf, { level: 9 }).length;
      wasmBrotli += zlib.brotliCompressSync(buf, {
        params: { [zlib.constants.BROTLI_PARAM_QUALITY]: 11 },
      }).length;
    } else if (name.endsWith(".css")) {
      const buf = fs.readFileSync(full);
      cssRaw += buf.length;
      cssGzip += zlib.gzipSync(buf, { level: 9 }).length;
      cssBrotli += zlib.brotliCompressSync(buf, {
        params: { [zlib.constants.BROTLI_PARAM_QUALITY]: 11 },
      }).length;
    }
  }
  console.log(
    `Projection vitrine B1+B2a+B2b (--features design-system) : WASM raw=${wasmRaw} o, gzip-9=${wasmGzip} o, brotli-11=${wasmBrotli} o ; CSS raw=${cssRaw} o, gzip-9=${cssGzip} o, brotli-11=${cssBrotli} o`,
  );
}

async function assertChartLabelsNoOverlap(page, labelContext) {
  const check = await page.evaluate(() => {
    const svg = document.querySelector('[data-testid="b2b-chart-wrap"] svg.ui-chart-svg');
    if (!svg) return { ok: false, reason: "SVG introuvable" };
    const directs = Array.from(svg.querySelectorAll(".ui-chart-direct-label"))
      .filter((el) => getComputedStyle(el).display !== "none")
      .map((el) => el.getBoundingClientRect());
    const yTicks = Array.from(svg.querySelectorAll(".ui-chart-y-tick")).map((el) =>
      el.getBoundingClientRect(),
    );

    const overlap = (a, b) =>
      !(a.right <= b.left - 4 || b.right <= a.left - 4 || a.bottom <= b.top - 2 || b.bottom <= a.top - 2);

    for (let i = 0; i < directs.length; i += 1) {
      for (let j = i + 1; j < directs.length; j += 1) {
        if (overlap(directs[i], directs[j])) {
          return { ok: false, reason: `Collision entre étiquettes directes ${i} et ${j}` };
        }
      }
      for (let k = 0; k < yTicks.length; k += 1) {
        if (overlap(directs[i], yTicks[k])) {
          return {
            ok: false,
            reason: `Collision étiquette directe ${i} (${JSON.stringify(directs[i])}) avec axe Y ${k} (${JSON.stringify(yTicks[k])})`,
          };
        }
      }
    }
    return { ok: true, directCount: directs.length, tickCount: yTicks.length };
  });
  assert.equal(check.ok, true, `${labelContext} : ${check.reason}`);
}

async function main() {
  const tmpDist = fs.mkdtempSync(path.join(os.tmpdir(), "sunustock-b2b-"));
  let server;
  let browser;

  try {
    console.log("Compilation temporaire vitrine B2b (--features design-system) ...");
    execFileSync(
      "trunk",
      ["build", "--release", "--features", "design-system", "--dist", tmpDist],
      { cwd: FRONTEND_DIR, stdio: "inherit" },
    );
    measureWasmProjection(tmpDist);

    const started = await startStaticServer(tmpDist);
    server = started.server;
    const { baseUrl } = started;

    const chromePath = resolveChromeExecutable();
    browser = await chromium.launch({
      headless: true,
      ...(chromePath ? { executablePath: chromePath } : {}),
      args: ["--no-sandbox"],
    });

    const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
    await context.addInitScript(() => {
      window.__cspViolations = [];
      window.addEventListener("securitypolicyviolation", (e) => {
        window.__cspViolations.push({
          directive: e.violatedDirective,
          uri: e.blockedURI,
        });
      });
    });

    const page = await context.newPage();
    const errors = [];
    page.on("pageerror", (e) => errors.push(`pageerror: ${e.message}`));
    page.on("console", (msg) => {
      if (msg.type() === "error") {
        errors.push(`console.error: ${msg.text()}`);
      }
    });

    await page.goto(`${baseUrl}/design-system`, { waitUntil: "networkidle" });
    await page.waitForSelector('[data-testid="b2b-kpi-hero"] .ui-kpi', { timeout: 15000 });

    // 1. KpiCard Hero + donnée financière masquée (jamais 0 FCFA)
    const heroKpi = page.locator('[data-testid="b2b-kpi-hero"] .ui-kpi');
    assert.equal(await heroKpi.getAttribute("data-kpi-hierarchy"), "hero");
    const heroText = (await heroKpi.textContent()) ?? "";
    assert.match(heroText, /1[\s\u202f]284[\s\u202f]750/);
    assert.ok(heroText.includes("FCFA") && heroText.includes("↑") && heroText.includes("+14,2"));

    const maskedKpiCount = await page.locator('[data-testid="b2b-kpi-masked"] .ui-kpi').count();
    assert.equal(maskedKpiCount, 0, "Money(None) ne doit rendre aucune carte KPI");
    const maskedText = (await page.locator('[data-testid="b2b-kpi-masked"]').textContent()) ?? "";
    assert.equal(maskedText.includes("0"), false, "Money(None) ne doit jamais afficher 0 FCFA");

    // 2. LineAreaChart : zéro dégradé, tableau .ui-sr-only, clavier + Escape, zéro collision
    const chartWrap = page.locator('[data-testid="b2b-chart-wrap"]');
    assert.equal(await chartWrap.locator("svg.ui-chart-svg linearGradient").count(), 0);
    assert.equal(await chartWrap.locator("table.ui-sr-only tbody tr").count(), 7);
    await assertChartLabelsNoOverlap(page, "Desktop 1440");

    const firstPoint = chartWrap.locator("g.ui-chart-point").first();
    await firstPoint.focus();
    const activeReadout = (await chartWrap.locator(".ui-chart-readout").textContent()) ?? "";
    assert.ok(
      activeReadout.includes("Mardi 8 déc.") && activeReadout.includes("FCFA"),
      `Readout clavier inattendu: ${activeReadout}`,
    );
    await page.keyboard.press("Escape");
    const idleReadout = (await chartWrap.locator(".ui-chart-readout").textContent()) ?? "";
    assert.ok(idleReadout.includes("Survolez"), `Readout après Escape inattendu: ${idleReadout}`);

    // 3. DataTable : tri API uniquement (ordre DOM inchangé), pagination curseur, états
    const tableWrap = page.locator('[data-testid="b2b-table-wrap"]');
    const initialRowKeys = await tableWrap
      .locator("tbody tr")
      .evaluateAll((rows) => rows.map((r) => r.getAttribute("data-row-key")));
    assert.deepEqual(initialRowKeys, ["m1", "m2", "m3", "m4", "m5"]);

    const amountSortBtn = tableWrap.locator("th button.ui-table-sort-btn", { hasText: "Montant" });
    await amountSortBtn.click();
    assert.equal(
      (await page.locator('[data-testid="b2b-sort-state"]').textContent())?.trim(),
      "Tri API demandé : amount:desc",
    );
    assert.equal(
      await tableWrap.locator("th", { hasText: "Montant" }).getAttribute("aria-sort"),
      "descending",
    );
    const afterSortRowKeys = await tableWrap
      .locator("tbody tr")
      .evaluateAll((rows) => rows.map((r) => r.getAttribute("data-row-key")));
    assert.deepEqual(
      afterSortRowKeys,
      initialRowKeys,
      "DataTable ne doit JAMAIS trier les lignes localement",
    );

    const nextPageBtn = tableWrap.locator('nav[aria-label="Pagination du tableau"] button', {
      hasText: "Suivant",
    });
    await nextPageBtn.click();
    assert.equal(
      (await page.locator('[data-testid="b2b-page-cursor"]').textContent())?.trim(),
      "Curseur actif : cursor_2026_12_14_1049",
    );

    // États Erreur + Réessayer
    await page.locator('[data-testid="b2b-table-state-error"] button').click();
    await tableWrap.locator(".ui-table-error").waitFor({ state: "visible" });
    await tableWrap.locator(".ui-table-error-actions button").click();
    await tableWrap.locator("tbody tr").first().waitFor({ state: "visible" });

    // 4. forced-colors: active et zoom 200 %
    await page.emulateMedia({ forcedColors: "active" });
    const fcBorder = await page.evaluate(() => {
      const bar = document.querySelector(".ui-kpi-accent-bar");
      const btn = document.querySelector(".ui-table-sort-btn");
      return {
        hasBar: Boolean(bar),
        btnFont: btn ? getComputedStyle(btn).fontWeight : "",
      };
    });
    assert.equal(fcBorder.hasBar, true);
    await page.emulateMedia({ forcedColors: "none" });

    for (const [w, h] of [
      [720, 450],
      [640, 400],
    ]) {
      await page.setViewportSize({ width: w, height: h });
      const overflow = await page.evaluate(
        () => document.documentElement.scrollWidth > window.innerWidth,
      );
      assert.equal(overflow, false, `Overflow horizontal en zoom 200 % (${w}x${h})`);
    }

    // 5. Captures des 6 PNG B2b centrées sur la section 7 (clair & sombre, 360 / 768 / 1440)
    fs.mkdirSync(SCREENSHOTS_DIR, { recursive: true });
    for (const theme of ["light", "dark"]) {
      await page.goto(`${baseUrl}/design-system?theme=${theme}`, { waitUntil: "networkidle" });
      await page.waitForSelector('[data-testid="b2b-table-wrap"] tbody tr', { timeout: 15000 });

      for (const [vw, vh] of [
        [1440, 900],
        [768, 1024],
        [360, 800],
      ]) {
        await page.setViewportSize({ width: vw, height: vh });
        const b2bSection = page.locator('[data-testid="b2b-section"]');
        await b2bSection.scrollIntoViewIfNeeded();
        await page.waitForTimeout(100);

        const overflow = await page.evaluate(
          () => document.documentElement.scrollWidth > window.innerWidth,
        );
        assert.equal(overflow, false, `Overflow horizontal sur ${theme} ${vw}x${vh}`);

        if (vw >= 768) {
          await assertChartLabelsNoOverlap(page, `${theme} ${vw}x${vh}`);
        } else {
          const cardDisplay = await page.evaluate(() => {
            const tr = document.querySelector('[data-testid="b2b-table-wrap"] tbody tr');
            return tr ? getComputedStyle(tr).display : "";
          });
          assert.equal(cardDisplay, "block", "Sous 768 px, les lignes du tableau doivent passer en cartes");
        }

        await b2bSection.screenshot({
          path: path.join(SCREENSHOTS_DIR, `b2b-${theme}-${vw}.png`),
        });
      }
    }

    const cspCount = await page.evaluate(() => window.__cspViolations.length);
    assert.equal(cspCount, 0, "Violations CSP détectées pendant verify-b2b");
    assert.deepEqual(errors, [], `Erreurs navigateur détectées: ${errors.join(" | ")}`);

    console.log(
      "PASS B2b E2E & captures : KpiCard (Hero + Money(None) masqué), LineAreaChart (0 dégradé, .ui-sr-only, focus+Escape, 0 collision), DataTable (tri API seul, pagination curseur, cartes < 768 px, états), forced-colors, zoom 200%, 6 PNG.",
    );
  } finally {
    if (browser) await browser.close();
    if (server) server.close();
    fs.rmSync(tmpDist, { recursive: true, force: true });
  }
}

main().catch((err) => {
  console.error(err);
  process.exit(1);
});
