import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import fs from "node:fs";
import http from "node:http";
import net from "node:net";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { chromium } from "playwright-core";
import pg from "pg";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = path.resolve(__dirname, "../..");
const FRONTEND_DIST = path.join(REPO_ROOT, "frontend", "dist");
const SCREENSHOTS_DIR = path.join(REPO_ROOT, "docs", "design", "screenshots", "p16a");

const ADMIN_EMAIL = "admin@sunustock.sn";
const ADMIN_PASSWORD = "AdminSunuStock#2026";
const MANAGER_EMAIL = "gestionnaire@sunustock.sn";
const MANAGER_PASSWORD = "GestSunuStock#2026";
const SELLER_EMAIL = "vendeur@sunustock.sn";
const SELLER_PASSWORD = "VendeurSunu#2026";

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
  throw new Error("Binaire sunustock-api introuvable. Compiler d'abord avec cargo build --bin sunustock-api.");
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

function attachGuards(page, label, errors, forbiddenResponses) {
  page.on("pageerror", (err) => errors.push(`${label} pageerror: ${err.message}`));
  page.on("console", (msg) => {
    if (msg.type() !== "error") return;
    const text = msg.text();
    const url = msg.location()?.url || "";
    const isExpectedRefresh401 =
      text.startsWith("Failed to load resource:") &&
      url.endsWith("/api/v1/auth/refresh") &&
      (text.includes("401 (Unauthorized)") || text.includes("403 (Forbidden)"));
    if (!isExpectedRefresh401) {
      errors.push(`${label} console.error (${url}): ${text}`);
    }
  });
  page.on("response", (resp) => {
    if (resp.status() === 403 && forbiddenResponses) {
      forbiddenResponses.push(`${resp.request().method()} ${resp.url()}`);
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

async function loginAs(page, baseUrl, email, password) {
  await page.goto(`${baseUrl}/login`, { waitUntil: "networkidle" });
  await page.locator('[data-testid="session-unauthenticated"]').waitFor({ timeout: 15000 });
  await page.locator("#login-email").fill(email);
  await page.locator("#login-password").fill(password);
  await page.locator('[data-testid="login-submit"]').click();
  await page.locator('[data-session-state="authenticated"]').waitFor({ timeout: 15000 });
  await page.locator('[data-testid="workspace-dashboard"]').waitFor({ timeout: 15000 });
}

async function waitForDashboardSettled(page, expectManagerBlocks) {
  await page.locator('[data-testid="dashboard-kpi-block"] .ui-kpi').first().waitFor({ timeout: 15000 });
  await page.locator('[data-testid="dashboard-chart-block"] .ui-chart').waitFor({ timeout: 15000 });
  await page.waitForFunction(
    () => document.querySelectorAll('[data-testid="dashboard-kpi-block"] .ui-skel').length === 0,
    null,
    { timeout: 15000 },
  );
  if (expectManagerBlocks) {
    await page.locator('[data-testid="dashboard-movements-block"]').waitFor({ timeout: 15000 });
    await page.waitForFunction(
      () =>
        document.querySelectorAll('[data-testid="dashboard-movements-block"] .ui-skel-table')
          .length === 0,
      null,
      { timeout: 15000 },
    );
  }
}

async function main() {
  if (!fs.existsSync(path.join(FRONTEND_DIST, "index.html"))) {
    throw new Error(`frontend/dist manquant (${FRONTEND_DIST}). Lancer trunk build --release d'abord.`);
  }
  fs.mkdirSync(SCREENSHOTS_DIR, { recursive: true });

  const databaseUrl = resolveDatabaseUrl();
  const db = new pg.Client({ connectionString: databaseUrl });
  await db.connect();

  const port = await allocateFreePort();
  const baseUrl = `http://127.0.0.1:${port}`;
  const childLogs = [];

  const openAlertsBefore = await db.query(
    "SELECT id FROM alerts WHERE status = 'open' ORDER BY created_at DESC",
  );
  const openAlertIds = openAlertsBefore.rows.map((r) => r.id);

  await db.query(
    "UPDATE users SET failed_login_attempts = 0, locked_until = NULL WHERE email = ANY($1)",
    [[ADMIN_EMAIL, MANAGER_EMAIL, SELLER_EMAIL]],
  );

  const apiProc = spawn(resolveApiBinary(), [], {
    cwd: REPO_ROOT,
    env: {
      ...process.env,
      APP_ENV: "development",
      RUST_LOG: "warn,sunustock_api=info",
      APP_HOST: "127.0.0.1",
      APP_PORT: String(port),
      DATABASE_URL: databaseUrl,
      FRONTEND_DIST_DIR: FRONTEND_DIST,
      OPENAPI_ENABLED: "false",
      JWT_SECRET: "sunustock_p16a_e2e_jwt_secret_minimum_32_chars",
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

    const runtimeErrors = [];
    const seller403 = [];

    // =========================================================================
    // 1. Parcours Administrateur : KPI, courbe 7 j, urgences, mouvements, export PDF
    // =========================================================================
    const adminCtx = await browser.newContext({
      viewport: { width: 1440, height: 900 },
      acceptDownloads: true,
    });
    const adminPage = await adminCtx.newPage();
    await installCspObserver(adminPage);
    attachGuards(adminPage, "p16a-admin", runtimeErrors, null);

    await loginAs(adminPage, baseUrl, ADMIN_EMAIL, ADMIN_PASSWORD);
    await waitForDashboardSettled(adminPage, true);

    const kpiText = await adminPage.locator('[data-testid="dashboard-kpi-block"]').textContent();
    assert(kpiText && kpiText.includes("Ventes du jour"), "KPI Hero manquant");
    assert(kpiText.includes("Stock vendable"), "KPI Stock vendable manquant");
    assert(kpiText.includes("Marge estimée"), "KPI Marge estimée manquant");
    assert(kpiText.includes("FCFA"), "Montant FCFA manquant sur KPI");

    const rowCount = await adminPage
      .locator('[data-testid="dashboard-movements-block"] tbody tr')
      .count();
    assert(rowCount >= 1 && rowCount <= 5, `Attendu 1..=5 mouvements, reçu ${rowCount}`);

    // Filtrage onglet Ventes puis retour à Tout
    await adminPage.locator("#dashboard-mov-tabs-tab-sale").click();
    await waitForDashboardSettled(adminPage, true);
    await adminPage.locator("#dashboard-mov-tabs-tab-all").click();
    await waitForDashboardSettled(adminPage, true);

    // Changement de dépôt dans la topbar
    const whOptions = await adminPage.locator(".ui-topbar-select option").evaluateAll((opts) =>
      opts.map((o) => ({ value: o.value, text: o.textContent })),
    );
    const singleWh = whOptions.find((o) => o.value && o.value !== "all");
    assert(singleWh, "Au moins un dépôt individuel attendu");
    await adminPage.locator(".ui-topbar-select").selectOption(singleWh.value);
    await waitForDashboardSettled(adminPage, true);
    await adminPage.locator(".ui-topbar-select").selectOption("all");
    await waitForDashboardSettled(adminPage, true);

    // Captures Admin propres en haut de page avant les toasts d'action (light 1440/768/360 + dark 1440)
    await setTheme(adminPage, "light");
    for (const width of [1440, 768, 360]) {
      const height = width === 360 ? 800 : 900;
      await adminPage.setViewportSize({ width, height });
      await adminPage.evaluate(() => window.scrollTo(0, 0));
      await adminPage.waitForTimeout(150);
      await checkNoHorizontalOverflow(adminPage, `p16a-admin-light-${width}`);
      await adminPage.screenshot({
        path: path.join(SCREENSHOTS_DIR, `dashboard-admin-light-${width}.png`),
        fullPage: false,
      });
    }
    await adminPage.setViewportSize({ width: 1440, height: 1180 });
    await adminPage.evaluate(() => window.scrollTo(0, 0));
    await setTheme(adminPage, "dark");
    await adminPage.waitForTimeout(120);
    await adminPage.screenshot({
      path: path.join(SCREENSHOTS_DIR, "dashboard-admin-dark-1440.png"),
      fullPage: false,
    });
    await adminPage.setViewportSize({ width: 1440, height: 900 });
    await setTheme(adminPage, "light");

    // Export inventaire PDF authentifié
    await adminPage.locator('[data-testid="btn-export-inventory"]').click();
    const exportDlg = adminPage.getByRole("dialog");
    await exportDlg.waitFor({ timeout: 5000 });
    const [download] = await Promise.all([
      adminPage.waitForEvent("download", { timeout: 20000 }),
      adminPage.locator('[data-testid="btn-export-pdf"]').click(),
    ]);
    const pdfPath = await download.path();
    assert(pdfPath, "Fichier PDF téléchargé introuvable");
    const pdfHeader = fs.readFileSync(pdfPath).subarray(0, 5).toString("ascii");
    assert.equal(pdfHeader, "%PDF-", `En-tête PDF invalide: ${pdfHeader}`);

    // Acquittement d'une alerte ouverte si présente (restaurée dans finally)
    const ackCount = await adminPage.locator('[data-testid="btn-ack-alert"]').count();
    if (ackCount > 0) {
      await adminPage.locator('[data-testid="btn-ack-alert"]').first().click();
      await adminPage
        .locator('[role="status"]')
        .filter({ hasText: "Alerte acquittée" })
        .first()
        .waitFor({ timeout: 10000 });
      await waitForDashboardSettled(adminPage, true);
    }

    const adminCsp = await adminPage.evaluate(() => window.__cspViolations || []);
    assert.equal(adminCsp.length, 0, `Violations CSP Admin: ${JSON.stringify(adminCsp)}`);
    await adminCtx.close();

    // =========================================================================
    // 2. Parcours Gestionnaire mobile 360px : À traiter maintenant AVANT Ventes du jour
    // =========================================================================
    const mgrCtx = await browser.newContext({ viewport: { width: 360, height: 800 } });
    const mgrPage = await mgrCtx.newPage();
    await installCspObserver(mgrPage);
    attachGuards(mgrPage, "p16a-manager", runtimeErrors, null);

    await loginAs(mgrPage, baseUrl, MANAGER_EMAIL, MANAGER_PASSWORD);
    await waitForDashboardSettled(mgrPage, true);

    const priorityAttr = await mgrPage
      .locator(".ui-dashboard-hero-grid")
      .getAttribute("data-priority-urgencies-mobile");
    assert.equal(priorityAttr, "true", "Gestionnaire mobile doit prioriser les urgences");

    const kpiBox = await mgrPage.locator('[data-testid="dashboard-kpi-block"]').boundingBox();
    const urgBox = await mgrPage.locator('[data-testid="dashboard-urgencies-block"]').boundingBox();
    assert(kpiBox && urgBox, "BoundingBox KPI/Urgences requis");
    assert(
      urgBox.y < kpiBox.y,
      `Sur mobile Gestionnaire, urgences (${urgBox.y}) doit précéder KPI (${kpiBox.y})`,
    );

    await checkNoHorizontalOverflow(mgrPage, "p16a-manager-light-360");
    await mgrPage.screenshot({
      path: path.join(SCREENSHOTS_DIR, "dashboard-manager-light-360.png"),
      fullPage: false,
    });

    const mgrCsp = await mgrPage.evaluate(() => window.__cspViolations || []);
    assert.equal(mgrCsp.length, 0, `Violations CSP Gestionnaire: ${JSON.stringify(mgrCsp)}`);
    await mgrCtx.close();

    // =========================================================================
    // 3. Parcours Vendeur : aucun coût, aucun BC, aucun mouvement, 0 HTTP 403
    // =========================================================================
    const sellerCtx = await browser.newContext({ viewport: { width: 1440, height: 900 } });
    const sellerPage = await sellerCtx.newPage();
    await installCspObserver(sellerPage);
    attachGuards(sellerPage, "p16a-seller", runtimeErrors, seller403);

    await loginAs(sellerPage, baseUrl, SELLER_EMAIL, SELLER_PASSWORD);
    await waitForDashboardSettled(sellerPage, false);

    const sellerKpiTxt = await sellerPage.locator('[data-testid="dashboard-kpi-block"]').textContent();
    assert(sellerKpiTxt && sellerKpiTxt.includes("Mes ventes du jour"), "Titre Vendeur attendu");
    assert(!sellerKpiTxt.includes("Stock vendable"), "Vendeur ne doit jamais voir Stock vendable");
    assert(!sellerKpiTxt.includes("Marge estimée"), "Vendeur ne doit jamais voir Marge estimée");
    assert.equal(
      await sellerPage.locator('[data-testid="dashboard-movements-block"]').count(),
      0,
      "Vendeur ne doit pas charger les mouvements",
    );
    assert.equal(
      await sellerPage.locator('[data-testid="btn-export-inventory"]').count(),
      0,
      "Vendeur ne doit pas voir Exporter inventaire",
    );
    assert.equal(
      await sellerPage.locator('[data-testid="btn-ack-alert"]').count(),
      0,
      "Vendeur ne doit pas voir le bouton Acquitter",
    );
    assert.equal(
      seller403.length,
      0,
      `Aucun 403 parasite attendu côté Vendeur: ${JSON.stringify(seller403)}`,
    );

    await checkNoHorizontalOverflow(sellerPage, "p16a-seller-light-1440");
    await sellerPage.screenshot({
      path: path.join(SCREENSHOTS_DIR, "dashboard-seller-light-1440.png"),
      fullPage: false,
    });

    const sellerCsp = await sellerPage.evaluate(() => window.__cspViolations || []);
    assert.equal(sellerCsp.length, 0, `Violations CSP Vendeur: ${JSON.stringify(sellerCsp)}`);
    await sellerCtx.close();

    assert.equal(
      runtimeErrors.length,
      0,
      `Erreurs console/page inattendues: ${JSON.stringify(runtimeErrors)}`,
    );
    console.log("PASS : verify-p16a.mjs complet (Admin, Gestionnaire mobile, Vendeur 0x403, export PDF %PDF-, acquittement, 6 PNG).");
  } finally {
    if (openAlertIds.length > 0) {
      await db
        .query(
          "UPDATE alerts SET status = 'open', acknowledged_by = NULL, acknowledged_at = NULL WHERE id = ANY($1) AND status <> 'open'",
          [openAlertIds],
        )
        .catch(() => {});
    }
    await db.end().catch(() => {});
    await browser.close().catch(() => {});
    if (apiProc.exitCode === null) {
      apiProc.kill("SIGTERM");
    }
  }
}

main().catch((err) => {
  console.error("ECHEC verify-p16a:", err);
  process.exit(1);
});
