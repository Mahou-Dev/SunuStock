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
const SCREENSHOTS_DIR = path.join(REPO_ROOT, "docs", "design", "screenshots", "lot-b2c");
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
      if (req.method === "POST" && reqUrl.pathname === "/api/v1/auth/logout") {
        res.writeHead(204, { "Cache-Control": "no-store" });
        res.end();
        return;
      }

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
    `Projection vitrine B1+B2a+B2b+B2c (--features design-system) : WASM raw=${wasmRaw} o, gzip-9=${wasmGzip} o, brotli-11=${wasmBrotli} o ; CSS raw=${cssRaw} o, gzip-9=${cssGzip} o, brotli-11=${cssBrotli} o`,
  );
}

async function main() {
  const tmpDist = fs.mkdtempSync(path.join(os.tmpdir(), "sunustock-b2c-"));
  let server;
  let browser;

  try {
    console.log("Compilation temporaire vitrine B2c (--features design-system) ...");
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

    await page.goto(`${baseUrl}/design-system/shell`, { waitUntil: "networkidle" });
    await page.waitForSelector('[data-testid="b2c-shell-content"]', { timeout: 15000 });

    // 1. Sidebar desktop + filtrage strict par rôle (Admin = 8, Gestionnaire = 7, Vendeur = 5)
    const asideLinks = page.locator('aside[aria-label="Navigation principale"] a.ui-sidebar-link');
    assert.equal(await asideLinks.count(), 8);

    const collapseBtn = page.locator("button.ui-sidebar-collapse-btn");
    await collapseBtn.click();
    assert.equal(await collapseBtn.getAttribute("aria-expanded"), "false");
    assert.equal(await page.locator(".ui-shell.is-sidebar-collapsed").count(), 1);
    await collapseBtn.click();
    assert.equal(await collapseBtn.getAttribute("aria-expanded"), "true");

    await page.locator('[data-testid="b2c-role-manager"] button').click();
    const managerHrefs = await asideLinks.evaluateAll((els) => els.map((e) => e.getAttribute("href")));
    assert.equal(managerHrefs.length, 7);
    assert.equal(managerHrefs.includes("/admin"), false);

    await page.locator('[data-testid="b2c-role-seller"] button').click();
    const sellerHrefs = await asideLinks.evaluateAll((els) => els.map((e) => e.getAttribute("href")));
    assert.equal(sellerHrefs.length, 5);
    for (const forbidden of ["/purchase-orders", "/reports", "/admin"]) {
      assert.equal(sellerHrefs.includes(forbidden), false, `Seller ne doit pas voir ${forbidden}`);
    }
    // Pour Seller, les deux KPI coûts/marges sont masqués (jamais 0 FCFA)
    assert.equal(await page.locator('[data-testid="b2c-hero-sales-block"] .ui-kpi').count(), 1);

    await page.locator('[data-testid="b2c-role-admin"] button').click();

    // 2. Fail-closed RG-23 si 0 dépôt affecté
    await page.locator('[data-testid="b2c-toggle-unassigned"] button').click();
    await page.locator('[data-testid="shell-no-warehouse-banner"]').waitFor({ state: "visible" });
    await page.locator('[data-testid="b2c-toggle-unassigned"] button').click();
    assert.equal(await page.locator('[data-testid="shell-no-warehouse-banner"]').count(), 0);

    // 3. OfflineBanner réactif aux événements navigateur online/offline
    await page.evaluate(() => window.dispatchEvent(new Event("offline")));
    await page.locator(".ui-offline-banner--offline").waitFor({ state: "visible" });
    await page.evaluate(() => window.dispatchEvent(new Event("online")));
    assert.equal(await page.locator(".ui-offline-banner").count(), 0);

    // 4. Menu utilisateur + hook de purge P17 à la déconnexion
    await page.locator("button.ui-user-chip").click();
    await page.locator('.ui-user-dropdown [role="menuitem"]', { hasText: "Se déconnecter" }).click();
    await page.waitForFunction(
      () => document.querySelector('[data-testid="b2c-cleanup-count"]')?.textContent?.trim() === "1",
    );

    // 5. Tablette 768 px : bouton menu + tiroir navigation + inert sur .ui-shell
    await page.setViewportSize({ width: 768, height: 1024 });
    const tabletMenuBtn = page.locator("button.ui-topbar-menu-btn");
    await tabletMenuBtn.waitFor({ state: "visible" });
    const tabletBtnBox = await tabletMenuBtn.boundingBox();
    assert.ok(tabletBtnBox && tabletBtnBox.width >= 44 && tabletBtnBox.height >= 44);
    await tabletMenuBtn.click();
    await page.locator('.ui-drawer[role="dialog"]').waitFor({ state: "visible" });
    assert.equal(await page.getAttribute(".ui-shell", "inert"), "");
    await page.keyboard.press("Escape");
    await page.locator('.ui-drawer[role="dialog"]').waitFor({ state: "detached" });
    assert.equal(await page.getAttribute(".ui-shell", "inert"), null);

    // 6. Mobile 360 px : BottomTabBar <= 4 primaires + Plus (>= 44 px), ordre urgences Gestionnaire, masquage dock
    await page.setViewportSize({ width: 360, height: 800 });
    const bottomLinks = page.locator("nav.ui-bottom-nav a.ui-bottom-link");
    assert.ok((await bottomLinks.count()) <= 4);
    const moreBtn = page.locator("nav.ui-bottom-nav button.ui-bottom-more-btn");
    const moreBox = await moreBtn.boundingBox();
    assert.ok(moreBox && moreBox.height >= 44);

    // Admin : ventes avant urgences
    const adminSalesBox = await page.locator('[data-testid="b2c-hero-sales-block"]').boundingBox();
    const adminUrgBox = await page.locator('[data-testid="b2c-urgencies-block"]').boundingBox();
    assert.ok(adminSalesBox && adminUrgBox && adminSalesBox.y < adminUrgBox.y);

    // Gestionnaire : urgences passent avant ventes (Arbitrage 2)
    await page.locator('[data-testid="b2c-role-manager"] button').click();
    await page.waitForTimeout(50);
    const mgrSalesBox = await page.locator('[data-testid="b2c-hero-sales-block"]').boundingBox();
    const mgrUrgBox = await page.locator('[data-testid="b2c-urgencies-block"]').boundingBox();
    assert.ok(
      mgrSalesBox && mgrUrgBox && mgrUrgBox.y < mgrSalesBox.y,
      `Sur mobile Gestionnaire, urgences (${mgrUrgBox?.y}) doivent précéder ventes (${mgrSalesBox?.y})`,
    );
    await page.locator('[data-testid="b2c-role-admin"] button').click();

    // Masquage dock mobile via MobileDockContext
    await page.locator('[data-testid="b2c-toggle-dock"] button').click();
    assert.equal(await page.locator("nav.ui-bottom-nav").count(), 0);
    await page.locator('[data-testid="b2c-toggle-dock"] button').click();
    await page.locator("nav.ui-bottom-nav").waitFor({ state: "visible" });

    // 7. forced-colors + zoom 200 %
    await page.emulateMedia({ forcedColors: "active" });
    const fcBorderW = await page.evaluate(() => {
      const btn = document.querySelector("button.ui-topbar-icon-btn");
      return btn ? parseFloat(getComputedStyle(btn).borderTopWidth) : 0;
    });
    assert.ok(fcBorderW >= 1);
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

    // 8. Captures des 6 PNG B2c (clair & sombre, 360 / 768 / 1440)
    fs.mkdirSync(SCREENSHOTS_DIR, { recursive: true });
    for (const theme of ["light", "dark"]) {
      await page.goto(`${baseUrl}/design-system/shell?theme=${theme}`, { waitUntil: "networkidle" });
      await page.waitForSelector('[data-testid="b2c-shell-content"]', { timeout: 15000 });

      for (const [vw, vh] of [
        [1440, 900],
        [768, 1024],
        [360, 800],
      ]) {
        await page.setViewportSize({ width: vw, height: vh });
        await page.waitForTimeout(100);
        const overflowDiag = await page.evaluate(() => {
          const sw = document.documentElement.scrollWidth;
          const iw = window.innerWidth;
          if (sw <= iw) return { overflow: false };
          const offenders = Array.from(document.querySelectorAll("*"))
            .map((el) => {
              const r = el.getBoundingClientRect();
              return { tag: el.tagName, cls: String(el.className || ""), right: r.right, left: r.left, w: r.width };
            })
            .filter((x) => x.right > iw + 0.5)
            .slice(0, 8);
          return { overflow: true, sw, iw, offenders };
        });
        assert.equal(
          overflowDiag.overflow,
          false,
          `Overflow horizontal sur ${theme} ${vw}x${vh} : ${JSON.stringify(overflowDiag)}`,
        );
        await page.screenshot({
          path: path.join(SCREENSHOTS_DIR, `b2c-${theme}-${vw}.png`),
        });
      }
    }

    const cspCount = await page.evaluate(() => window.__cspViolations.length);
    assert.equal(cspCount, 0, "Violations CSP détectées pendant verify-b2c");
    assert.deepEqual(errors, [], `Erreurs navigateur détectées: ${errors.join(" | ")}`);

    console.log(
      "PASS B2c E2E & captures : AppShell (Sidebar, Topbar, BottomTabBar, Drawer), RBAC (8/7/5), RG-23 fail-closed, OfflineBanner, hook purge P17, ordre mobile Gestionnaire, forced-colors, zoom 200%, 6 PNG.",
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
