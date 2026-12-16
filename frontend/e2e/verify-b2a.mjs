import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import http from "node:http";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { chromium } from "playwright-core";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = path.resolve(__dirname, "../..");
const FRONTEND_DIR = path.join(REPO_ROOT, "frontend");
const SCREENSHOTS_DIR = path.join(REPO_ROOT, "docs", "design", "screenshots", "lot-b2a");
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

async function main() {
  const tmpDist = fs.mkdtempSync(path.join(os.tmpdir(), "sunustock-b2a-"));
  let server;
  let browser;

  try {
    console.log("Compilation temporaire vitrine B2a (--features design-system) ...");
    execFileSync(
      "trunk",
      ["build", "--release", "--features", "design-system", "--dist", tmpDist],
      { cwd: FRONTEND_DIR, stdio: "inherit" },
    );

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
    await page.waitForSelector('main[data-app-shell-root="true"]', { timeout: 15000 });

    // 1. Dialog : role=dialog, aria-modal, aria-labelledby, fond inert, piège Tab/Shift+Tab, Escape + retour focus
    const openDialogBtn = page.locator('[data-testid="b2a-open-dialog"] button');
    await openDialogBtn.focus();
    await openDialogBtn.click();

    const dialog = page.locator('.ui-dialog[role="dialog"]');
    await dialog.waitFor({ state: "visible" });
    assert.equal(await dialog.getAttribute("aria-modal"), "true");
    assert.ok(await dialog.getAttribute("aria-labelledby"));
    assert.equal(await page.getAttribute('[data-app-shell-root="true"]', "inert"), "");

    // Attendre que request_animation_frame focalise le premier élément du dialogue
    await page.waitForFunction(() => {
      const dlg = document.querySelector('.ui-dialog[role="dialog"]');
      return Boolean(dlg && document.activeElement && dlg.contains(document.activeElement));
    });

    // Boucler Tab / Shift+Tab : le focus ne doit jamais sortir du dialogue
    for (let i = 0; i < 6; i += 1) {
      await page.keyboard.press("Tab");
      const inside = await page.evaluate(() => {
        const dlg = document.querySelector('.ui-dialog[role="dialog"]');
        return Boolean(dlg && document.activeElement && dlg.contains(document.activeElement));
      });
      assert.equal(inside, true, `Tab #${i} est sorti du dialogue`);
    }
    for (let i = 0; i < 6; i += 1) {
      await page.keyboard.press("Shift+Tab");
      const inside = await page.evaluate(() => {
        const dlg = document.querySelector('.ui-dialog[role="dialog"]');
        return Boolean(dlg && document.activeElement && dlg.contains(document.activeElement));
      });
      assert.equal(inside, true, `Shift+Tab #${i} est sorti du dialogue`);
    }

    await page.keyboard.press("Escape");
    await dialog.waitFor({ state: "detached" });
    assert.equal(await page.getAttribute('[data-app-shell-root="true"]', "inert"), null);
    await page.waitForFunction(() =>
      Boolean(document.activeElement?.closest('[data-testid="b2a-open-dialog"]')),
    );

    // 2. ConfirmDialog : ouverture et annulation
    const openConfirmBtn = page.locator('[data-testid="b2a-open-confirm"] button');
    await openConfirmBtn.click();
    const confirmDlg = page.locator('.ui-dialog[role="dialog"]');
    await confirmDlg.waitFor({ state: "visible" });
    await page.keyboard.press("Escape");
    await confirmDlg.waitFor({ state: "detached" });

    // 3. Drawer sur 360 px : feuille basse pleine largeur, Escape + retour focus
    await page.setViewportSize({ width: 360, height: 800 });
    const openDrawerBtn = page.locator('[data-testid="b2a-open-drawer"] button');
    await openDrawerBtn.focus();
    await openDrawerBtn.click();
    const drawer = page.locator('.ui-drawer[role="dialog"]');
    await drawer.waitFor({ state: "visible" });
    await page.waitForFunction(() => {
      const drw = document.querySelector('.ui-drawer[role="dialog"]');
      return Boolean(drw && document.activeElement && drw.contains(document.activeElement));
    });
    const drawerBox = await drawer.boundingBox();
    assert.ok(drawerBox && drawerBox.width >= 355, `Drawer mobile trop étroit: ${JSON.stringify(drawerBox)}`);
    assert.ok(drawerBox.y + drawerBox.height >= 790, `Drawer doit être collé en bas sur mobile: ${JSON.stringify(drawerBox)}`);
    await page.keyboard.press("Escape");
    await drawer.waitFor({ state: "detached" });
    await page.waitForFunction(() =>
      Boolean(document.activeElement?.closest('[data-testid="b2a-open-drawer"]')),
    );
    await page.setViewportSize({ width: 1440, height: 900 });

    // 4. Toast : régions polite/assertive, action "Annuler", erreur Danger persistante > 2.5 s
    const politeRegion = page.locator('.ui-toast-region--polite[aria-live="polite"]');
    const assertiveRegion = page.locator('.ui-toast-region--assertive[aria-live="assertive"]');
    assert.equal(await politeRegion.count(), 1);
    assert.equal(await assertiveRegion.count(), 1);

    await page.locator('[data-testid="b2a-toast-undo"] button').click();
    const statusToast = politeRegion.locator('[role="status"]');
    await statusToast.waitFor({ state: "visible" });
    await statusToast.locator('button.ui-btn', { hasText: "Annuler" }).click();
    assert.equal(
      (await page.locator('[data-testid="b2a-undo-status"]').textContent())?.trim(),
      "Retrait annulé",
    );

    // Toast succès auto-disparaît (1 800 ms) alors que l'erreur Danger reste visible au-delà de 2 500 ms
    await page.locator('[data-testid="b2a-toast-undo"] button').click();
    await page.locator('[data-testid="b2a-toast-error"] button').click();
    const dangerToast = assertiveRegion.locator('[role="alert"][data-toast-tone="danger"]');
    await dangerToast.waitFor({ state: "visible" });
    await page.waitForTimeout(2_600);
    assert.equal(await statusToast.count(), 0, "Le toast succès aurait dû se fermer automatiquement");
    assert.equal(await dangerToast.count(), 1, "Le toast Danger ne doit JAMAIS disparaître seul");

    // 5. Tooltip : focus clavier ouvre, aria-describedby lié, Escape ferme
    const tipTriggerBtn = page.locator('[data-testid="b2a-tooltip-wrap"] button');
    await tipTriggerBtn.focus();
    const tipWrap = page.locator('[data-testid="b2a-tooltip-wrap"] .ui-tooltip-wrap');
    assert.equal(await tipWrap.getAttribute("data-open"), "true");
    const tipRole = tipWrap.locator('[role="tooltip"]');
    const tipId = await tipRole.getAttribute("id");
    assert.equal(
      await tipWrap.locator('.ui-tooltip-trigger').getAttribute("aria-describedby"),
      tipId,
    );
    await page.keyboard.press("Escape");
    assert.equal(await tipWrap.getAttribute("data-open"), "false");

    // 6. forced-colors: active sur Dialog, Toast, Tooltip
    await openDialogBtn.click();
    await dialog.waitFor({ state: "visible" });
    await page.emulateMedia({ forcedColors: "active" });
    const fcStyles = await page.evaluate(() => {
      const d = document.querySelector(".ui-dialog");
      const t = document.querySelector(".ui-toast");
      return {
        dialogBorderW: parseFloat(getComputedStyle(d).borderTopWidth),
        dialogBorderS: getComputedStyle(d).borderTopStyle,
        toastBorderW: parseFloat(getComputedStyle(t).borderTopWidth),
        toastBorderS: getComputedStyle(t).borderTopStyle,
      };
    });
    assert.ok(fcStyles.dialogBorderW >= 1 && fcStyles.dialogBorderS === "solid");
    assert.ok(fcStyles.toastBorderW >= 1 && fcStyles.toastBorderS === "solid");
    await page.emulateMedia({ forcedColors: "none" });
    await page.keyboard.press("Escape");
    await dialog.waitFor({ state: "detached" });

    // 7. Zoom 200 % simulé (720×450 & 640×400) avec Dialog ouvert : zéro overflow horizontal
    await openDialogBtn.click();
    await dialog.waitFor({ state: "visible" });
    for (const [w, h] of [
      [720, 450],
      [640, 400],
    ]) {
      await page.setViewportSize({ width: w, height: h });
      const overflow = await page.evaluate(
        () => document.documentElement.scrollWidth > window.innerWidth,
      );
      assert.equal(overflow, false, `Débordement horizontal avec Dialog en zoom 200 % (${w}x${h})`);
    }
    await page.keyboard.press("Escape");
    await dialog.waitFor({ state: "detached" });

    // 8. Captures des 6 PNG B2a (clair & sombre, 360 / 768 / 1440)
    // - 1440 & 768 : Dialog ouvert + toast erreur persistante visible
    // - 360 : Drawer feuille basse + toast erreur persistante visible
    fs.mkdirSync(SCREENSHOTS_DIR, { recursive: true });
    for (const theme of ["light", "dark"]) {
      await page.goto(`${baseUrl}/design-system?theme=${theme}`, { waitUntil: "networkidle" });
      await page.waitForSelector('main[data-app-shell-root="true"]', { timeout: 15000 });
      await page.locator('[data-testid="b2a-toast-error"] button').click();

      for (const [vw, vh] of [
        [1440, 900],
        [768, 1024],
      ]) {
        await page.setViewportSize({ width: vw, height: vh });
        await page.locator('[data-testid="b2a-open-dialog"] button').click();
        await page.locator('.ui-dialog[role="dialog"]').waitFor({ state: "visible" });
        await page.waitForTimeout(120);
        const overflow = await page.evaluate(
          () => document.documentElement.scrollWidth > window.innerWidth,
        );
        assert.equal(overflow, false, `Overflow sur ${theme} ${vw}x${vh}`);
        await page.screenshot({
          path: path.join(SCREENSHOTS_DIR, `b2a-${theme}-${vw}.png`),
        });
        await page.keyboard.press("Escape");
        await page.locator('.ui-dialog[role="dialog"]').waitFor({ state: "detached" });
      }

      await page.setViewportSize({ width: 360, height: 800 });
      await page.locator('[data-testid="b2a-open-drawer"] button').click();
      await page.locator('.ui-drawer[role="dialog"]').waitFor({ state: "visible" });
      await page.waitForTimeout(120);
      const overflow360 = await page.evaluate(
        () => document.documentElement.scrollWidth > window.innerWidth,
      );
      assert.equal(overflow360, false, `Overflow sur ${theme} 360x800`);
      await page.screenshot({
        path: path.join(SCREENSHOTS_DIR, `b2a-${theme}-360.png`),
      });
      await page.keyboard.press("Escape");
      await page.locator('.ui-drawer[role="dialog"]').waitFor({ state: "detached" });
    }

    const cspCount = await page.evaluate(() => window.__cspViolations.length);
    assert.equal(cspCount, 0, "Violations CSP détectées pendant verify-b2a");
    assert.deepEqual(errors, [], `Erreurs navigateur détectées: ${errors.join(" | ")}`);

    console.log(
      "PASS B2a E2E & captures : Dialog (inert, Tab/Shift+Tab, Escape, focus return), ConfirmDialog, Drawer mobile bottom-sheet, Toast (polite/assertive, Danger persistant, Annuler), Tooltip, forced-colors, zoom 200%, 6 PNG.",
    );
  } finally {
    await browser?.close();
    server?.close();
    fs.rmSync(tmpDist, { recursive: true, force: true });
  }
}

main().catch((err) => {
  console.error(err);
  process.exit(1);
});
