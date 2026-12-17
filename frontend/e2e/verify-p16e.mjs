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
const SCREENSHOTS_DIR = path.join(REPO_ROOT, "docs", "design", "screenshots", "p16e");

const ADMIN_EMAIL = "admin@sunustock.sn";
const ADMIN_PASSWORD = "AdminSunuStock#2026";
const MANAGER_EMAIL = "gestionnaire@sunustock.sn";
const MANAGER_PASSWORD = "GestSunuStock#2026";
const SELLER_EMAIL = "vendeur@sunustock.sn";
const SELLER_PASSWORD = "VendeurSunu#2026";
const BOUCOTTE_WAREHOUSE_ID = "01930000-0000-7000-8100-000000000002";

function loadDotEnvValue(key) {
  const envPath = path.join(REPO_ROOT, ".env");
  if (!fs.existsSync(envPath)) return undefined;
  for (const rawLine of fs.readFileSync(envPath, "utf8").split(/\r?\n/)) {
    const line = rawLine.trim();
    if (!line || line.startsWith("#")) continue;
    const eq = line.indexOf("=");
    if (eq <= 0 || line.slice(0, eq).trim() !== key) continue;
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
  throw new Error("Binaire sunustock-api introuvable.");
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
      if (!addr || typeof addr === "string") {
        srv.close();
        reject(new Error("Port libre introuvable"));
        return;
      }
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

function attachGuards(page, label, errors, forbiddenResponses, seenPaths) {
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
  page.on("request", (req) => {
    if (seenPaths) {
      try {
        seenPaths.push(`${req.method()} ${new URL(req.url()).pathname}`);
      } catch {
        // Ignorer URL non HTTP
      }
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
    `[${label}] Débordement horizontal : scrollWidth=${scrollWidth} > clientWidth=${clientWidth}`,
  );
}

async function dismissToasts(page) {
  await page.locator(".ui-toast-actions button").evaluateAll((btns) => {
    for (const btn of btns) btn.click();
  });
  await page.waitForTimeout(100);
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
}

async function openAlertsViaSidebar(page) {
  await Promise.all([
    page.waitForResponse(
      (r) =>
        (r.url().endsWith("/api/v1/alerts") || r.url().includes("/api/v1/alerts?")) &&
        r.request().method() === "GET" &&
        r.status() === 200,
      { timeout: 15000 },
    ),
    page.locator('aside a[href="/alerts"]').click(),
  ]);
  await page.locator('[data-testid="alerts-page"]').waitFor({ timeout: 15000 });
}

async function main() {
  if (!fs.existsSync(path.join(FRONTEND_DIST, "index.html"))) {
    throw new Error(`frontend/dist manquant (${FRONTEND_DIST}).`);
  }
  fs.mkdirSync(SCREENSHOTS_DIR, { recursive: true });

  const databaseUrl = resolveDatabaseUrl();
  const db = new pg.Client({ connectionString: databaseUrl });
  await db.connect();
  await db.query(
    "UPDATE users SET failed_login_attempts = 0, locked_until = NULL WHERE email = ANY($1)",
    [[ADMIN_EMAIL, MANAGER_EMAIL, SELLER_EMAIL]],
  );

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
      DATABASE_URL: databaseUrl,
      FRONTEND_DIST_DIR: FRONTEND_DIST,
      OPENAPI_ENABLED: "false",
      JWT_SECRET: "sunustock_p16e_e2e_jwt_secret_minimum_32_chars",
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

  let ackedAlertSnapshot = null;
  let createdRuleId = null;

  try {
    await waitForReady(baseUrl, childLogs, apiProc);

    // =========================================================================
    // PARCOURS 1 : Admin (3 onglets, filtres, Drawer, acquittement, règles CRUD + AL5, File d'envoi, 360px)
    // =========================================================================
    const adminErrors = [];
    const admin403 = [];
    const adminCtx = await browser.newContext({ viewport: { width: 1440, height: 900 } });
    const page = await adminCtx.newPage();
    await installCspObserver(page);
    attachGuards(page, "p16e-admin", adminErrors, admin403);

    await loginAs(page, baseUrl, ADMIN_EMAIL, ADMIN_PASSWORD);
    await openAlertsViaSidebar(page);

    await page.locator("#alerts-tab-alerts").waitFor({ timeout: 10000 });
    await page.locator("#alerts-tab-rules").waitFor({ timeout: 10000 });
    await page.locator("#alerts-tab-notifications").waitFor({ timeout: 10000 });
    await page.locator("tbody tr.ui-table-row").first().waitFor({ timeout: 15000 });

    // Capture 1 : vue Admin Alertes (clair 1440 px)
    await setTheme(page, "light");
    await page.waitForTimeout(150);
    await checkNoHorizontalOverflow(page, "p16e-admin-light-1440");
    await page.screenshot({
      path: path.join(SCREENSHOTS_DIR, "alerts-admin-light-1440.png"),
      fullPage: false,
    });

    // Filtre statut=open puis retour ""
    await Promise.all([
      page.waitForResponse(
        (r) =>
          r.url().includes("/api/v1/alerts?") &&
          r.url().includes("status=open") &&
          r.status() === 200,
        { timeout: 10000 },
      ),
      page.locator('[data-testid="alerts-filter-status"]').selectOption("open"),
    ]);
    await page.locator("tbody tr.ui-table-row").first().waitFor({ timeout: 10000 });

    // Capture 2 : Drawer détail alerte à 768 px (clair)
    await page.setViewportSize({ width: 768, height: 1024 });
    await page.locator("tbody tr.ui-table-row td").first().click();
    await page.locator('[data-testid="alert-detail-drawer"]').waitFor({ timeout: 10000 });
    await checkNoHorizontalOverflow(page, "p16e-drawer-light-768");
    await page.screenshot({
      path: path.join(SCREENSHOTS_DIR, "alerts-drawer-light-768.png"),
      fullPage: false,
    });

    // Acquittement depuis le Drawer (POST /api/v1/alerts/{id}/acknowledge -> 200)
    const ackBtnCount = await page.locator('[data-testid="btn-drawer-ack-alert"]').count();
    assert(ackBtnCount > 0, "Le bouton Acquitter dans le tiroir doit être présent pour une alerte open");
    const [ackResp] = await Promise.all([
      page.waitForResponse(
        (r) =>
          r.url().includes("/api/v1/alerts/") &&
          r.url().endsWith("/acknowledge") &&
          r.request().method() === "POST",
        { timeout: 10000 },
      ),
      page.locator('[data-testid="btn-drawer-ack-alert"]').click(),
    ]);
    assert.equal(ackResp.status(), 200, `Acquittement attendu 200, reçu ${ackResp.status()}`);
    const ackedAlert = await ackResp.json();
    ackedAlertSnapshot = ackedAlert.id;
    assert.equal(ackedAlert.status, "acknowledged");
    await page.locator('button[aria-label="Fermer la fenêtre"]').click();
    await page
      .locator('[data-testid="alert-detail-drawer"]')
      .waitFor({ state: "detached", timeout: 5000 });
    await dismissToasts(page);

    // Réinitialiser le filtre statut avant mobile / suite
    await Promise.all([
      page.waitForResponse(
        (r) => r.url().includes("/api/v1/alerts?") && r.status() === 200,
        { timeout: 10000 },
      ),
      page.locator('[data-testid="alerts-filter-status"]').selectOption(""),
    ]);

    // Capture 5 : Mobile 360 px clair sur onglet Alertes
    await page.setViewportSize({ width: 360, height: 800 });
    await page.waitForTimeout(150);
    await checkNoHorizontalOverflow(page, "p16e-mobile-light-360");
    await page.screenshot({
      path: path.join(SCREENSHOTS_DIR, "alerts-mobile-light-360.png"),
      fullPage: false,
    });

    // Onglet Règles d'alerte (sombre 1440 px) + CRUD + AL5 warning
    await page.setViewportSize({ width: 1440, height: 900 });
    await setTheme(page, "dark");
    await Promise.all([
      page.waitForResponse(
        (r) =>
          r.url().endsWith("/api/v1/alert-rules") &&
          r.request().method() === "GET" &&
          r.status() === 200,
        { timeout: 15000 },
      ),
      page.locator("#alerts-tab-rules").click(),
    ]);
    await page.locator('[data-testid="btn-new-alert-rule"]').waitFor({ timeout: 10000 });
    await page.waitForTimeout(150);
    await checkNoHorizontalOverflow(page, "p16e-rules-dark-1440");
    await page.screenshot({
      path: path.join(SCREENSHOTS_DIR, "alerts-rules-dark-1440.png"),
      fullPage: false,
    });

    // Ouvrir modal création règle : test AL5 (seuil = 0) puis valeur valide = 12
    await page.locator('[data-testid="btn-new-alert-rule"]').click();
    await page.locator('[data-testid="rule-type"]').waitFor({ timeout: 5000 });
    await page.locator('[data-testid="rule-type"]').selectOption("low_stock");
    await page.locator('[data-testid="rule-warehouse"]').selectOption(BOUCOTTE_WAREHOUSE_ID);
    await page.locator('[data-testid="rule-scope"]').selectOption("global");
    await page.locator('[data-testid="rule-min-threshold"]').fill("0");
    await page.locator('text="Seuil à 0"').waitFor({ timeout: 5000 });
    await page.locator('[data-testid="rule-min-threshold"]').fill("12");

    const [createRuleResp] = await Promise.all([
      page.waitForResponse(
        (r) =>
          r.url().endsWith("/api/v1/alert-rules") &&
          r.request().method() === "POST",
        { timeout: 10000 },
      ),
      page.locator('[data-testid="btn-submit-alert-rule"]').click(),
    ]);
    assert.equal(createRuleResp.status(), 201, `Création règle attendue 201, reçue ${createRuleResp.status()}`);
    const createdRule = await createRuleResp.json();
    createdRuleId = createdRule.id;
    await page
      .locator('[data-testid="rule-type"]')
      .waitFor({ state: "detached", timeout: 5000 });
    await dismissToasts(page);

    // Édition de la règle créée via data-row-key (seuil -> 15)
    const createdEditBtn = page.locator(
      `tr[data-row-key="${createdRuleId}"] [data-testid="btn-edit-alert-rule"]`,
    );
    await createdEditBtn.waitFor({ timeout: 10000 });
    await createdEditBtn.click();
    await page.locator('[data-testid="rule-min-threshold"]').waitFor({ timeout: 5000 });
    await page.locator('[data-testid="rule-min-threshold"]').fill("15");
    const [patchRuleResp] = await Promise.all([
      page.waitForResponse(
        (r) =>
          r.url().includes(`/api/v1/alert-rules/${createdRuleId}`) &&
          r.request().method() === "PATCH",
        { timeout: 10000 },
      ),
      page.locator('[data-testid="btn-submit-alert-rule"]').click(),
    ]);
    assert.equal(patchRuleResp.status(), 200, `Modification règle attendue 200, reçue ${patchRuleResp.status()}`);
    await page
      .locator('[data-testid="rule-min-threshold"]')
      .waitFor({ state: "detached", timeout: 5000 });
    await dismissToasts(page);

    // Suppression de la règle créée (ConfirmDialog -> DELETE 204)
    await page
      .locator(`tr[data-row-key="${createdRuleId}"] [data-testid="btn-delete-alert-rule"]`)
      .click();
    await page.locator('.ui-confirm-stack button:has-text("Supprimer")').waitFor({ timeout: 5000 });
    const [delRuleResp] = await Promise.all([
      page.waitForResponse(
        (r) =>
          r.url().includes(`/api/v1/alert-rules/${createdRuleId}`) &&
          r.request().method() === "DELETE",
        { timeout: 10000 },
      ),
      page.locator('.ui-confirm-stack button:has-text("Supprimer")').click(),
    ]);
    assert(
      delRuleResp.status() === 204 || delRuleResp.status() === 200,
      `Suppression règle attendue 204/200, reçue ${delRuleResp.status()}`,
    );
    createdRuleId = null;
    await page
      .locator(".ui-confirm-stack")
      .waitFor({ state: "detached", timeout: 5000 });
    await dismissToasts(page);

    // Onglet File d'envoi (sombre 768 px)
    await page.setViewportSize({ width: 768, height: 1024 });
    const [notifResp] = await Promise.all([
      page.waitForResponse(
        (r) => r.url().includes("/api/v1/notifications") && r.request().method() === "GET",
        { timeout: 15000 },
      ),
      page.locator("#alerts-tab-notifications").click(),
    ]);
    assert.equal(notifResp.status(), 200, `Notifications attendu 200, reçu ${notifResp.status()}`);
    await page.locator('[data-testid="notif-filter-status"]').waitFor({ timeout: 10000 });
    await page.waitForTimeout(200);
    await checkNoHorizontalOverflow(page, "p16e-notifications-dark-768");
    await page.screenshot({
      path: path.join(SCREENSHOTS_DIR, "alerts-notifications-dark-768.png"),
      fullPage: false,
    });

    assert.equal(admin403.length, 0, `Requêtes 403 Admin: ${JSON.stringify(admin403)}`);
    const adminCsp = await page.evaluate(() => window.__cspViolations || []);
    assert.equal(adminCsp.length, 0, `Violations CSP Admin: ${JSON.stringify(adminCsp)}`);
    assert.equal(adminErrors.length, 0, `Erreurs Admin: ${JSON.stringify(adminErrors)}`);
    await adminCtx.close();

    // =========================================================================
    // PARCOURS 2 : Gestionnaire de stock (2 onglets uniquement, 0 appel /notifications, 0 HTTP 403)
    // =========================================================================
    const mgrErrors = [];
    const mgr403 = [];
    const mgrPaths = [];
    const mgrCtx = await browser.newContext({ viewport: { width: 1440, height: 900 } });
    const mgrPage = await mgrCtx.newPage();
    await installCspObserver(mgrPage);
    attachGuards(mgrPage, "p16e-manager", mgrErrors, mgr403, mgrPaths);

    await loginAs(mgrPage, baseUrl, MANAGER_EMAIL, MANAGER_PASSWORD);
    const mgrPathsBefore = mgrPaths.length;
    await openAlertsViaSidebar(mgrPage);
    await mgrPage.locator("#alerts-tab-alerts").waitFor({ timeout: 10000 });
    await mgrPage.locator("#alerts-tab-rules").waitFor({ timeout: 10000 });
    assert.equal(
      await mgrPage.locator("#alerts-tab-notifications").count(),
      0,
      "L'onglet File d'envoi doit être masqué pour StockManager",
    );
    await Promise.all([
      mgrPage.waitForResponse(
        (r) =>
          r.url().endsWith("/api/v1/alert-rules") &&
          r.request().method() === "GET" &&
          r.status() === 200,
        { timeout: 15000 },
      ),
      mgrPage.locator("#alerts-tab-rules").click(),
    ]);
    await mgrPage.locator('[data-testid="btn-new-alert-rule"]').waitFor({ timeout: 10000 });
    await checkNoHorizontalOverflow(mgrPage, "p16e-manager-1440");

    const mgrCalls = mgrPaths.slice(mgrPathsBefore).filter((p) => p.includes("/notifications"));
    assert.equal(mgrCalls.length, 0, `StockManager ne doit jamais appeler /notifications: ${JSON.stringify(mgrCalls)}`);
    assert.equal(mgr403.length, 0, `Requêtes 403 StockManager: ${JSON.stringify(mgr403)}`);
    const mgrCsp = await mgrPage.evaluate(() => window.__cspViolations || []);
    assert.equal(mgrCsp.length, 0, `Violations CSP StockManager: ${JSON.stringify(mgrCsp)}`);
    assert.equal(mgrErrors.length, 0, `Erreurs StockManager: ${JSON.stringify(mgrErrors)}`);
    await mgrCtx.close();

    // =========================================================================
    // PARCOURS 3 : Vendeur (lecture seule AL6, 0 onglet, 0 acquitter, 0 /alert-rules|/notifications|/acknowledge, 0 HTTP 403)
    // =========================================================================
    const sellerErrors = [];
    const seller403 = [];
    const sellerPaths = [];
    const sellerCtx = await browser.newContext({ viewport: { width: 1440, height: 900 } });
    const sellerPage = await sellerCtx.newPage();
    await installCspObserver(sellerPage);
    attachGuards(sellerPage, "p16e-seller", sellerErrors, seller403, sellerPaths);

    await loginAs(sellerPage, baseUrl, SELLER_EMAIL, SELLER_PASSWORD);
    const sellerPathsBefore = sellerPaths.length;
    await openAlertsViaSidebar(sellerPage);
    await sellerPage.locator("tbody tr.ui-table-row").first().waitFor({ timeout: 15000 });

    assert.equal(await sellerPage.locator('[role="tab"]').count(), 0, "Vendeur ne doit voir aucun onglet sur /alerts");
    assert.equal(await sellerPage.locator('[data-testid="btn-ack-alert"]').count(), 0, "Vendeur ne doit voir aucun bouton Acquitter");
    assert.equal(await sellerPage.locator('[data-testid="btn-new-alert-rule"]').count(), 0);

    // Ouvrir le tiroir minimal en lecture seule (0 bouton Acquitter)
    await sellerPage.locator("tbody tr.ui-table-row td").first().click();
    await sellerPage.locator('[data-testid="alert-detail-drawer"]').waitFor({ timeout: 10000 });
    assert.equal(await sellerPage.locator('[data-testid="btn-drawer-ack-alert"]').count(), 0);
    await sellerPage.locator('button[aria-label="Fermer la fenêtre"]').click();
    await sellerPage
      .locator('[data-testid="alert-detail-drawer"]')
      .waitFor({ state: "detached", timeout: 5000 });

    await setTheme(sellerPage, "light");
    await sellerPage.waitForTimeout(150);
    await checkNoHorizontalOverflow(sellerPage, "p16e-seller-light-1440");
    await sellerPage.screenshot({
      path: path.join(SCREENSHOTS_DIR, "alerts-seller-light-1440.png"),
      fullPage: false,
    });

    const sellerForbiddenCalls = sellerPaths
      .slice(sellerPathsBefore)
      .filter(
        (p) =>
          p.includes("/alert-rules") ||
          p.includes("/notifications") ||
          p.includes("/acknowledge"),
      );
    assert.equal(
      sellerForbiddenCalls.length,
      0,
      `Vendeur ne doit appeler aucune route admin/gestionnaire: ${JSON.stringify(sellerForbiddenCalls)}`,
    );
    assert.equal(seller403.length, 0, `Requêtes 403 Vendeur: ${JSON.stringify(seller403)}`);
    const sellerCsp = await sellerPage.evaluate(() => window.__cspViolations || []);
    assert.equal(sellerCsp.length, 0, `Violations CSP Vendeur: ${JSON.stringify(sellerCsp)}`);
    assert.equal(sellerErrors.length, 0, `Erreurs Vendeur: ${JSON.stringify(sellerErrors)}`);
    await sellerCtx.close();

    console.log(
      "PASS : verify-p16e.mjs complet (Admin 3 onglets + Drawer + ack 200 + règles CRUD 201/200/204 + AL5 + notifications 200 + StockManager 2 onglets 0x403 + Vendeur lecture seule AL6 0x403, 6 PNG).",
    );
  } finally {
    if (ackedAlertSnapshot) {
      await db
        .query(
          "UPDATE alerts SET status = 'open', acknowledged_by = NULL, acknowledged_at = NULL WHERE id = $1",
          [ackedAlertSnapshot],
        )
        .catch(() => {});
    }
    if (createdRuleId) {
      await db.query("DELETE FROM alert_rules WHERE id = $1", [createdRuleId]).catch(() => {});
    }
    await db.end().catch(() => {});
    await browser.close().catch(() => {});
    if (apiProc.exitCode === null) {
      apiProc.kill("SIGTERM");
    }
  }
}

main().catch((err) => {
  console.error("ECHEC verify-p16e:", err);
  process.exit(1);
});
