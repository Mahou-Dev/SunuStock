import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import fs from "node:fs";
import http from "node:http";
import net from "node:net";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { chromium } from "playwright-core";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = path.resolve(__dirname, "../..");
const FRONTEND_DIST = path.join(REPO_ROOT, "frontend", "dist");
const SCREENSHOTS_DIR = path.join(REPO_ROOT, "docs", "design", "screenshots", "lot-c");

const ADMIN_EMAIL = "admin@sunustock.sn";
const ADMIN_PASSWORD = "AdminSunuStock#2026";
const SELLER_EMAIL = "vendeur@sunustock.sn";
const SELLER_PASSWORD = "VendeurSunu#2026";
const ALLOWED_STORAGE_KEYS = new Set(["sunustock.theme", "sunustock.density"]);

function loadDotEnvValue(key) {
  const envPath = path.join(REPO_ROOT, ".env");
  if (!fs.existsSync(envPath)) return undefined;
  for (const rawLine of fs.readFileSync(envPath, "utf8").split(/\r?\n/)) {
    const line = rawLine.trim();
    if (!line || line.startsWith("#")) continue;
    const eq = line.indexOf("=");
    if (eq <= 0) continue;
    if (line.slice(0, eq).trim() !== key) continue;
    let val = line.slice(eq + 1).trim();
    if (
      (val.startsWith('"') && val.endsWith('"')) ||
      (val.startsWith("'") && val.endsWith("'"))
    ) {
      val = val.slice(1, -1);
    }
    return val;
  }
  return undefined;
}

function resolveDatabaseUrl() {
  return (
    process.env.DATABASE_URL ||
    loadDotEnvValue("DATABASE_URL") ||
    "postgres://sunustock:sunustock@localhost:5434/sunustock"
  );
}

function resolveApiBinary() {
  if (process.env.SUNUSTOCK_API_BIN && fs.existsSync(process.env.SUNUSTOCK_API_BIN)) {
    return process.env.SUNUSTOCK_API_BIN;
  }
  for (const candidate of [
    path.join(REPO_ROOT, "target", "debug", "sunustock-api"),
    path.join(REPO_ROOT, "target", "release", "sunustock-api"),
  ]) {
    if (fs.existsSync(candidate)) return candidate;
  }
  throw new Error("Binaire sunustock-api introuvable. Compiler d'abord avec cargo build -p sunustock-api.");
}

function resolveChromeExecutable() {
  for (const candidate of [
    process.env.PLAYWRIGHT_CHROME_PATH,
    "/usr/bin/google-chrome",
    "/usr/bin/chromium",
    "/usr/bin/chromium-browser",
  ].filter(Boolean)) {
    if (fs.existsSync(candidate)) return candidate;
  }
  return undefined;
}

function allocateFreePort() {
  return new Promise((resolve, reject) => {
    const srv = net.createServer();
    srv.unref();
    srv.on("error", reject);
    srv.listen(0, "127.0.0.1", () => {
      const addr = srv.address();
      srv.close(() => resolve(addr.port));
    });
  });
}

async function httpRequest(url) {
  return new Promise((resolve, reject) => {
    const req = http.request(url, { method: "GET" }, (res) => {
      const chunks = [];
      res.on("data", (c) => chunks.push(c));
      res.on("end", () =>
        resolve({
          status: res.statusCode ?? 0,
          headers: res.headers,
          body: Buffer.concat(chunks).toString("utf8"),
        }),
      );
    });
    req.on("error", reject);
    req.end();
  });
}

async function waitForReady(baseUrl, childLogs, child) {
  for (let i = 0; i < 60; i++) {
    if (child.exitCode !== null) {
      throw new Error(
        `sunustock-api s'est arrêté (code=${child.exitCode}). Logs:\n${childLogs.join("")}`,
      );
    }
    try {
      const resp = await httpRequest(`${baseUrl}/ready`);
      if (resp.status === 200) return;
    } catch {
      // Attente démarrage API
    }
    await new Promise((r) => setTimeout(r, 250));
  }
  throw new Error(`Timeout attente /ready. Logs:\n${childLogs.join("")}`);
}

function attachGuards(page, label, errors, allowLogin401) {
  page.on("pageerror", (err) => errors.push(`${label} pageerror: ${err.message}`));
  page.on("console", (msg) => {
    if (msg.type() !== "error") return;
    const text = msg.text();
    const url = msg.location()?.url || "";
    const isExpectedRefresh401 =
      text.startsWith("Failed to load resource:") &&
      url.endsWith("/api/v1/auth/refresh") &&
      (text.includes("401 (Unauthorized)") || text.includes("403 (Forbidden)"));
    const isExpectedWrongLogin401 =
      allowLogin401() &&
      text.startsWith("Failed to load resource:") &&
      url.endsWith("/api/v1/auth/login") &&
      text.includes("401 (Unauthorized)");
    if (!isExpectedRefresh401 && !isExpectedWrongLogin401) {
      errors.push(`${label} console.error (${url}): ${text}`);
    }
  });
  page.on("requestfailed", (req) => {
    const errText = req.failure()?.errorText || "";
    if (!errText.includes("ERR_ABORTED")) {
      errors.push(`${label} requestfailed ${req.url()}: ${errText}`);
    }
  });
}

async function installCspObserver(page) {
  await page.addInitScript(() => {
    window.__cspViolations = [];
    document.addEventListener("securitypolicyviolation", (e) => {
      window.__cspViolations.push({
        directive: e.violatedDirective,
        effective: e.effectiveDirective,
        blockedURI: e.blockedURI,
        sourceFile: e.sourceFile,
        lineNumber: e.lineNumber,
      });
    });
  });
}

async function checkNoHorizontalOverflow(page, label) {
  const { scrollWidth, clientWidth } = await page.evaluate(() => ({
    scrollWidth: document.documentElement.scrollWidth,
    clientWidth: document.documentElement.clientWidth,
  }));
  assert(
    scrollWidth <= clientWidth + 1,
    `[${label}] Débordement horizontal détecté : scrollWidth=${scrollWidth} > clientWidth=${clientWidth}`,
  );
}

async function assertStorageWhitelist(page, label) {
  const entries = await page.evaluate(() => ({
    local: Object.entries(localStorage),
    session: Object.entries(sessionStorage),
  }));
  assert.equal(entries.session.length, 0, `[${label}] sessionStorage doit être vide`);
  for (const [k, v] of entries.local) {
    assert(ALLOWED_STORAGE_KEYS.has(k), `[${label}] clé localStorage non autorisée: ${k}`);
    assert(!String(v).includes("eyJ"), `[${label}] contenu suspect dans localStorage[${k}]`);
  }
}

async function setTheme(page, targetTheme) {
  const current = await page.evaluate(
    () => document.documentElement.getAttribute("data-theme") || "light",
  );
  if (current !== targetTheme) {
    await page.locator('[data-testid="btn-toggle-theme"]').click();
    await page.waitForFunction(
      (expected) => document.documentElement.getAttribute("data-theme") === expected,
      targetTheme,
      { timeout: 5000 },
    );
  }
}

async function measure3GLogin(browser, baseUrl) {
  const context = await browser.newContext({ viewport: { width: 360, height: 800 } });
  const page = await context.newPage();
  const cdp = await context.newCDPSession(page);
  await cdp.send("Network.enable");
  await cdp.send("Network.setCacheDisabled", { cacheDisabled: true });
  await cdp.send("Network.emulateNetworkConditions", {
    offline: false,
    latency: 150,
    downloadThroughput: Math.floor((1.6 * 1024 * 1024) / 8),
    uploadThroughput: Math.floor((750 * 1024) / 8),
  });

  const t0 = Date.now();
  await page.goto(`${baseUrl}/login`, { waitUntil: "load" });
  await page.locator('[data-testid="session-unauthenticated"]').waitFor({ timeout: 30000 });
  const interactiveWallMs = Date.now() - t0;

  const perf = await page.evaluate(() => {
    const nav = performance.getEntriesByType("navigation")[0];
    const fcpEntry = performance
      .getEntriesByType("paint")
      .find((entry) => entry.name === "first-contentful-paint");
    const resources = performance.getEntriesByType("resource").map((r) => ({
      name: r.name.split("/").pop(),
      transferSize: r.transferSize,
      encodedBodySize: r.encodedBodySize,
      durationMs: Math.round(r.duration),
    }));
    const totalTransfer =
      (nav ? nav.transferSize : 0) + resources.reduce((acc, r) => acc + r.transferSize, 0);
    return {
      domContentLoadedMs: nav ? Math.round(nav.domContentLoadedEventEnd) : null,
      loadMs: nav ? Math.round(nav.loadEventEnd) : null,
      fcpMs: fcpEntry ? Math.round(fcpEntry.startTime) : null,
      totalTransferBytes: totalTransfer,
      resources,
    };
  });

  await context.close();
  return { ...perf, interactiveWallMs };
}

async function main() {
  if (!fs.existsSync(path.join(FRONTEND_DIST, "index.html"))) {
    throw new Error(`frontend/dist manquant (${FRONTEND_DIST}). Lancer trunk build --release d'abord.`);
  }
  fs.mkdirSync(SCREENSHOTS_DIR, { recursive: true });

  const port = await allocateFreePort();
  const baseUrl = `http://127.0.0.1:${port}`;
  const childLogs = [];

  const apiProc = spawn(resolveApiBinary(), [], {
    cwd: REPO_ROOT,
    env: {
      ...process.env,
      APP_ENV: "development",
      RUST_LOG: "warn,sunustock_api=info",
      APP_HOST: "127.0.0.1",
      APP_PORT: String(port),
      DATABASE_URL: resolveDatabaseUrl(),
      FRONTEND_DIST_DIR: FRONTEND_DIST,
      OPENAPI_ENABLED: "false",
      JWT_SECRET: "sunustock_lot_c_e2e_jwt_secret_minimum_32_chars",
      CORS_ALLOWED_ORIGINS: baseUrl,
      COOKIE_SECURE: "false",
      AUTH_REFRESH_GRACE_SECONDS: "20",
      AUTH_RATE_LIMIT_PER_SECOND: "50",
      AUTH_RATE_LIMIT_BURST: "100",
    },
    stdio: ["ignore", "pipe", "pipe"],
  });
  apiProc.stdout.on("data", (d) => childLogs.push(d.toString()));
  apiProc.stderr.on("data", (d) => childLogs.push(d.toString()));

  const browser = await chromium.launch({
    headless: true,
    executablePath: resolveChromeExecutable(),
    args: ["--no-sandbox", "--disable-dev-shm-usage"],
  });

  try {
    await waitForReady(baseUrl, childLogs, apiProc);

    // 1. Contrat API 404 JSON hors SPA
    const api404 = await httpRequest(`${baseUrl}/api/v1/does-not-exist`);
    assert.equal(api404.status, 404, "/api/v1/does-not-exist doit répondre 404");
    assert(
      String(api404.headers["content-type"] || "").includes("application/problem+json"),
      "404 API doit être en application/problem+json",
    );

    // 2. Mesure 3G simulée sur /login (note: lighthouse CLI absent localement)
    const metrics3G = await measure3GLogin(browser, baseUrl);
    console.log(
      `MÉTRIQUES 3G /login (CDP 1.6 Mbps / 150ms RTT, sans Lighthouse CLI): FCP=${metrics3G.fcpMs} ms, DCL=${metrics3G.domContentLoadedMs} ms, Load=${metrics3G.loadMs} ms, Interactive=${metrics3G.interactiveWallMs} ms, Transfer=${metrics3G.totalTransferBytes} B`,
    );

    const runtimeErrors = [];
    let expectingLogin401 = false;
    const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
    const page = await context.newPage();
    await installCspObserver(page);
    attachGuards(page, "lot-c", runtimeErrors, () => expectingLogin401);

    // 3. /login : absence jauge mot de passe, erreur RFC 7807, captures clair/sombre 360/768/1440, zoom 200%, forced-colors
    await page.goto(`${baseUrl}/login`, { waitUntil: "networkidle" });
    await page.locator('[data-testid="session-unauthenticated"]').waitFor({ timeout: 15000 });
    assert.equal(
      await page.locator(".ui-pwd-meter").count(),
      0,
      "LoginPage ne doit jamais afficher de jauge de mot de passe",
    );

    // Test erreur mauvais mot de passe RFC 7807
    expectingLogin401 = true;
    await page.locator("#login-email").fill(ADMIN_EMAIL);
    await page.locator("#login-password").fill("MauvaisMotDePasse!99");
    await page.locator('[data-testid="login-submit"]').click();
    await page.locator('[data-testid="auth-error"]').waitFor({ timeout: 10000 });
    expectingLogin401 = false;
    const authErrText = await page.locator('[data-testid="auth-error"]').textContent();
    assert(
      authErrText && authErrText.trim().length > 5,
      `Message d'erreur auth attendu, reçu: ${authErrText}`,
    );

    // Recharger proprement pour captures visuelles login
    await page.goto(`${baseUrl}/login`, { waitUntil: "networkidle" });
    await page.locator('[data-testid="session-unauthenticated"]').waitFor({ timeout: 15000 });
    for (const theme of ["light", "dark"]) {
      await setTheme(page, theme);
      for (const width of [1440, 768, 360]) {
        const height = width === 360 ? 800 : 900;
        await page.setViewportSize({ width, height });
        await page.waitForTimeout(100);
        await checkNoHorizontalOverflow(page, `login-${theme}-${width}`);
        await page.screenshot({
          path: path.join(SCREENSHOTS_DIR, `login-${theme}-${width}.png`),
          fullPage: true,
        });
      }
    }

    // Zoom 200% simulé (largeur CSS équivalente 640 px sur écran 1280 px)
    await page.setViewportSize({ width: 640, height: 500 });
    await page.waitForTimeout(80);
    await checkNoHorizontalOverflow(page, "login-zoom-200pct");

    // Forced-colors active sur /login
    await page.setViewportSize({ width: 1440, height: 900 });
    await setTheme(page, "light");
    await page.emulateMedia({ forcedColors: "active" });
    const submitBox = await page.locator('[data-testid="login-submit"]').boundingBox();
    assert(submitBox && submitBox.height >= 40, "Bouton login doit rester visible en forced-colors");
    await page.emulateMedia({ forcedColors: "none" });

    // 4. Connexion Admin -> AppShell + entrepôts PostgreSQL + captures clair/sombre 360/768/1440
    await page.locator("#login-email").fill(ADMIN_EMAIL);
    await page.locator("#login-password").fill(ADMIN_PASSWORD);
    await page.locator('[data-testid="login-submit"]').click();
    await page.locator('[data-session-state="authenticated"]').waitFor({ timeout: 15000 });
    await page.locator('[data-testid="workspace-dashboard"]').waitFor({ timeout: 15000 });
    await page.waitForFunction(
      () => document.querySelectorAll(".ui-topbar-select option").length >= 2,
      null,
      { timeout: 15000 },
    );
    const whCount = await page.locator(".ui-topbar-select option").count();
    assert(whCount >= 2, `Entrepôts réels attendus depuis PostgreSQL, reçu ${whCount}`);

    for (const theme of ["light", "dark"]) {
      await setTheme(page, theme);
      for (const width of [1440, 768, 360]) {
        const height = width === 360 ? 800 : 900;
        await page.setViewportSize({ width, height });
        await page.waitForTimeout(120);
        await checkNoHorizontalOverflow(page, `shell-${theme}-${width}`);
        await page.screenshot({
          path: path.join(SCREENSHOTS_DIR, `shell-${theme}-${width}.png`),
          fullPage: false,
        });
      }
    }

    // 5. ChangePasswordDialog (jauge indicative + mention "indicatif" + Échap)
    await page.setViewportSize({ width: 1440, height: 900 });
    await setTheme(page, "light");
    await page.locator(".ui-user-chip").click();
    await page.getByRole("menuitem", { name: "Changer le mot de passe" }).click();
    const dialog = page.getByRole("dialog");
    await dialog.waitFor({ timeout: 5000 });
    await dialog.locator(".ui-pwd-meter").waitFor({ timeout: 5000 });
    const dialogText = await dialog.textContent();
    assert(
      dialogText && dialogText.toLowerCase().includes("indicatif"),
      "ChangePasswordDialog doit mentionner le caractère indicatif de la jauge",
    );
    await page.keyboard.press("Escape");
    await dialog.waitFor({ state: "detached", timeout: 5000 });

    // 6. Pages 404 (/route-inconnue et /design-system absent en prod), 403 (/403), 500 (/error)
    await page.evaluate(() => {
      window.history.pushState(null, "", "/design-system");
      window.dispatchEvent(new PopStateEvent("popstate"));
    });
    await page.locator('[data-testid="page-404"]').waitFor({ timeout: 5000 });
    assert.equal(
      await page.locator('[data-ds-marker]').count(),
      0,
      "Vitrine /design-system ne doit jamais exister en build prod",
    );

    await setTheme(page, "dark");
    await page.evaluate(() => {
      window.history.pushState(null, "", "/route-inconnue");
      window.dispatchEvent(new PopStateEvent("popstate"));
    });
    await page.locator('[data-testid="page-404"]').waitFor({ timeout: 5000 });
    await page.waitForTimeout(80);
    await page.screenshot({
      path: path.join(SCREENSHOTS_DIR, "error-404-dark-1440.png"),
      fullPage: false,
    });
    await page.locator('[data-testid="error-go-home"]').click();
    await page.locator('[data-testid="workspace-dashboard"]').waitFor({ timeout: 5000 });

    await setTheme(page, "light");
    await page.evaluate(() => {
      window.history.pushState(null, "", "/403");
      window.dispatchEvent(new PopStateEvent("popstate"));
    });
    await page.locator('[data-testid="page-403"]').waitFor({ timeout: 5000 });
    await page.waitForTimeout(80);
    await page.screenshot({
      path: path.join(SCREENSHOTS_DIR, "error-403-light-1440.png"),
      fullPage: false,
    });

    await page.evaluate(() => {
      window.history.pushState(null, "", "/error");
      window.dispatchEvent(new PopStateEvent("popstate"));
    });
    await page.locator('[data-testid="page-500"]').waitFor({ timeout: 5000 });
    await page.locator('[data-testid="error-retry"]').click();
    await page.locator('[data-testid="error-go-home"]').click();
    await page.locator('[data-testid="workspace-dashboard"]').waitFor({ timeout: 5000 });

    // 7. Déconnexion puis test garde RBAC Vendeur (/admin et /reports -> 403)
    await page.locator('[data-testid="btn-logout"]').click();
    await page.locator('[data-testid="session-unauthenticated"]').waitFor({ timeout: 10000 });

    await page.locator("#login-email").fill(SELLER_EMAIL);
    await page.locator("#login-password").fill(SELLER_PASSWORD);
    await page.locator('[data-testid="login-submit"]').click();
    await page.locator('[data-session-state="authenticated"]').waitFor({ timeout: 15000 });

    for (const forbiddenPath of ["/admin", "/reports"]) {
      await page.evaluate((p) => {
        window.history.pushState(null, "", p);
        window.dispatchEvent(new PopStateEvent("popstate"));
      }, forbiddenPath);
      await page.locator('[data-testid="page-403"]').waitFor({ timeout: 5000 });
    }

    await assertStorageWhitelist(page, "lot-c-end");

    const cspViolations = await page.evaluate(() => window.__cspViolations || []);
    assert.equal(cspViolations.length, 0, `Violations CSP: ${JSON.stringify(cspViolations)}`);

    assert.equal(
      runtimeErrors.length,
      0,
      `Erreurs console/page inattendues: ${JSON.stringify(runtimeErrors)}`,
    );

    console.log("PASS : verify-lot-c.mjs complet (login, AppShell, ChangePasswordDialog, 403/404/500, RBAC Vendeur, 3G, zoom 200%, forced-colors, 14 captures PNG).");
  } finally {
    await browser.close().catch(() => {});
    if (apiProc.exitCode === null) {
      apiProc.kill("SIGTERM");
    }
  }
}

main().catch((err) => {
  console.error("ECHEC verify-lot-c:", err);
  process.exit(1);
});
