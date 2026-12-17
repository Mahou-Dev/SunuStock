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
const SCREENSHOTS_DIR = path.join(REPO_ROOT, "docs", "design", "screenshots", "p16d");

const ADMIN_EMAIL = "admin@sunustock.sn";
const ADMIN_PASSWORD = "AdminSunuStock#2026";
const SELLER_EMAIL = "vendeur@sunustock.sn";
const SELLER_PASSWORD = "VendeurSunu#2026";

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

async function submitAdjustment(page, { warehouseId, productId, direction, quantity, reason }) {
  await page.locator('[data-testid="btn-open-adjustment"]').click();
  await page.locator('[data-testid="adj-warehouse"]').waitFor({ timeout: 5000 });
  await page.locator('[data-testid="adj-warehouse"]').selectOption(warehouseId);
  await page.locator('[data-testid="adj-product"]').selectOption(productId);
  await page.locator('[data-testid="adj-direction"]').selectOption(direction);
  await page.locator('[data-testid="adj-quantity"]').fill(quantity);
  await page.locator('[data-testid="adj-reason"]').fill(reason);

  const [adjResp] = await Promise.all([
    page.waitForResponse(
      (r) => r.url().includes("/api/v1/stock/adjustments") && r.request().method() === "POST",
      { timeout: 10000 },
    ),
    page.locator('[data-testid="btn-submit-adjustment"]').click(),
  ]);
  assert.equal(adjResp.status(), 201, `Ajustement attendu 201, reçu ${adjResp.status()}`);
  await page.locator('[data-testid="adj-warehouse"]').waitFor({ state: "detached", timeout: 5000 });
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
    [[ADMIN_EMAIL, SELLER_EMAIL]],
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
      JWT_SECRET: "sunustock_p16d_e2e_jwt_secret_minimum_32_chars",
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

    // =========================================================================
    // PARCOURS 1 : Admin (/movements : niveaux, lots, ajustement, casse, mouvements, XLSX, transferts)
    // =========================================================================
    const adminErrors = [];
    const admin403 = [];
    const adminCtx = await browser.newContext({
      viewport: { width: 1440, height: 900 },
      acceptDownloads: true,
    });
    const page = await adminCtx.newPage();
    await installCspObserver(page);
    attachGuards(page, "p16d-admin", adminErrors, admin403, null);

    await loginAs(page, baseUrl, ADMIN_EMAIL, ADMIN_PASSWORD);
    const [levelsResp] = await Promise.all([
      page.waitForResponse(
        (r) => r.url().includes("/api/v1/stock/levels") && r.status() === 200,
        { timeout: 15000 },
      ),
      page.locator('aside a[href="/movements"]').click(),
    ]);
    await page.locator('[data-testid="movements-page"]').waitFor({ timeout: 15000 });
    await page.locator("tbody tr.ui-table-row").first().waitFor({ timeout: 15000 });

    const levelsJson = await levelsResp.json();
    assert(Array.isArray(levelsJson.items) && levelsJson.items.length > 0, "Niveaux seed vides");
    const safeItem =
      levelsJson.items.find(
        (i) => !i.is_perishable && i.available_valid_quantity_millis >= 5000,
      ) || levelsJson.items[0];
    const batchItem =
      levelsJson.items.find((i) => Array.isArray(i.batches) && i.batches.length > 0) ||
      levelsJson.items[0];

    const headerText = await page.locator("thead").innerText();
    assert(/CUMP/i.test(headerText), `Colonne Valeur CUMP attendue côté Admin, reçu: ${headerText}`);
    assert.equal(await page.locator('[data-testid="btn-open-adjustment"]').count(), 1);
    assert.equal(await page.locator('[data-testid="btn-open-output"]').count(), 1);
    assert.equal(await page.locator("#stock-mov-tab-movements").count(), 1);
    assert.equal(await page.locator("#stock-mov-tab-transfers").count(), 1);

    await setTheme(page, "light");
    await page.waitForTimeout(150);
    await checkNoHorizontalOverflow(page, "p16d-admin-levels-light-1440");
    await page.screenshot({
      path: path.join(SCREENSHOTS_DIR, "stock-levels-admin-light-1440.png"),
      fullPage: false,
    });

    // Tiroir lots sur tablette 768 px
    await page.setViewportSize({ width: 768, height: 1024 });
    await page
      .locator(`tbody tr[data-row-key="${batchItem.product_id}-${batchItem.warehouse_id}"]`)
      .click();
    await page.locator('[data-testid="stock-batches-drawer"]').waitFor({ timeout: 5000 });
    await page.waitForTimeout(150);
    await checkNoHorizontalOverflow(page, "p16d-drawer-light-768");
    await page.screenshot({
      path: path.join(SCREENSHOTS_DIR, "stock-batches-drawer-light-768.png"),
      fullPage: false,
    });
    await page.keyboard.press("Escape");
    await page.locator('[data-testid="stock-batches-drawer"]').waitFor({
      state: "detached",
      timeout: 5000,
    });

    await page.setViewportSize({ width: 1440, height: 900 });

    // Ajustement +1 puis compensation -1 sur article non périssable
    await submitAdjustment(page, {
      warehouseId: safeItem.warehouse_id,
      productId: safeItem.product_id,
      direction: "increase",
      quantity: "1",
      reason: "E2E P16D test ajustement entree",
    });
    await submitAdjustment(page, {
      warehouseId: safeItem.warehouse_id,
      productId: safeItem.product_id,
      direction: "decrease",
      quantity: "1",
      reason: "E2E P16D compensation ajustement",
    });

    // Sortie Casse / Vol (avec Idempotency-Key) puis compensation +1
    await page.locator('[data-testid="btn-open-output"]').click();
    await page.locator('[data-testid="out-warehouse"]').waitFor({ timeout: 5000 });
    await page.locator('[data-testid="out-warehouse"]').selectOption(safeItem.warehouse_id);
    await page.locator('[data-testid="out-product"]').selectOption(safeItem.product_id);
    await page.locator('[data-testid="out-type"]').selectOption("breakage");
    await page.locator('[data-testid="out-quantity"]').fill("1");
    await page.locator('[data-testid="out-reason"]').fill("casse_manutention");
    await page
      .locator('[data-testid="out-comment"]')
      .fill("E2E P16D test casse sac eventre quai");

    const [outResp] = await Promise.all([
      page.waitForResponse(
        (r) => r.url().includes("/api/v1/stock/outputs") && r.request().method() === "POST",
        { timeout: 10000 },
      ),
      page.locator('[data-testid="btn-submit-output"]').click(),
    ]);
    assert.equal(outResp.status(), 201, `Casse attendu 201, reçu ${outResp.status()}`);
    const outHeaders = outResp.request().headers();
    assert(
      typeof outHeaders["idempotency-key"] === "string" && outHeaders["idempotency-key"].length > 10,
      "Idempotency-Key manquante sur POST /stock/outputs",
    );
    await page.locator('[data-testid="out-warehouse"]').waitFor({
      state: "detached",
      timeout: 5000,
    });

    // Compensation +1 suite au test casse
    await submitAdjustment(page, {
      warehouseId: safeItem.warehouse_id,
      productId: safeItem.product_id,
      direction: "increase",
      quantity: "1",
      reason: "E2E P16D compensation casse test",
    });

    // Onglet Mouvements + pagination curseur + export XLSX
    const [movResp] = await Promise.all([
      page.waitForResponse(
        (r) => r.url().includes("/api/v1/stock/movements") && r.status() === 200,
        { timeout: 15000 },
      ),
      page.locator("#stock-mov-tab-movements").click(),
    ]);
    const movJson = await movResp.json();
    assert(Array.isArray(movJson.items) && movJson.items.length > 0, "Grand livre seed vide");
    await page.locator("tbody tr.ui-table-row").first().waitFor({ timeout: 10000 });

    await setTheme(page, "dark");
    await dismissToasts(page);
    await page.waitForTimeout(150);
    await checkNoHorizontalOverflow(page, "p16d-movements-dark-1440");
    await page.screenshot({
      path: path.join(SCREENSHOTS_DIR, "stock-movements-dark-1440.png"),
      fullPage: false,
    });

    // Mobile 360px mode clair sur Mouvements
    await setTheme(page, "light");
    await page.setViewportSize({ width: 360, height: 800 });
    await dismissToasts(page);
    await page.waitForTimeout(150);
    await checkNoHorizontalOverflow(page, "p16d-movements-light-360");
    await page.screenshot({
      path: path.join(SCREENSHOTS_DIR, "stock-movements-light-360.png"),
      fullPage: false,
    });
    await page.setViewportSize({ width: 1440, height: 900 });

    if (movJson.has_more && movJson.next_cursor) {
      await Promise.all([
        page.waitForResponse(
          (r) =>
            r.url().includes("/api/v1/stock/movements") &&
            r.url().includes("cursor=") &&
            r.status() === 200,
          { timeout: 10000 },
        ),
        page.locator('button:has-text("Suivant")').click(),
      ]);
      await page.locator("tbody tr.ui-table-row").first().waitFor({ timeout: 10000 });
    }

    const [download, xlsxResp] = await Promise.all([
      page.waitForEvent("download", { timeout: 15000 }),
      page.waitForResponse(
        (r) => r.url().includes("/api/v1/reports/stock-movements.xlsx"),
        { timeout: 15000 },
      ),
      page.locator('[data-testid="btn-export-movements-xlsx"]').click(),
    ]);
    assert.equal(xlsxResp.status(), 200, `Export XLSX attendu 200, reçu ${xlsxResp.status()}`);
    assert(download.suggestedFilename().endsWith(".xlsx"), "Extension .xlsx attendue");
    const dlPath = await download.path();
    assert(dlPath, "Chemin fichier XLSX téléchargé indisponible");
    const dlBytes = fs.readFileSync(dlPath);
    assert.equal(dlBytes.subarray(0, 2).toString("ascii"), "PK", "En-tête ZIP/XLSX PK invalide");

    // Onglet Transferts : création + capture dark 768 + annulation (restitution du stock)
    await Promise.all([
      page.waitForResponse(
        (r) => r.url().includes("/api/v1/transfers") && r.status() === 200,
        { timeout: 15000 },
      ),
      page.locator("#stock-mov-tab-transfers").click(),
    ]);

    await page.locator('[data-testid="btn-new-transfer"]').click();
    await page.locator('[data-testid="tr-source-wh"]').waitFor({ timeout: 5000 });
    await page.locator('[data-testid="tr-source-wh"]').selectOption(safeItem.warehouse_id);
    const destOption = await page
      .locator('[data-testid="tr-dest-wh"] option')
      .evaluateAll((opts, srcId) => {
        const candidate = opts.find((o) => o.value && o.value !== srcId);
        return candidate ? candidate.value : "";
      }, safeItem.warehouse_id);
    assert(destOption, "Aucun dépôt destination distinct trouvé pour le transfert");
    await page.locator('[data-testid="tr-dest-wh"]').selectOption(destOption);
    await page.locator('[data-testid="tr-line-product-0"]').selectOption(safeItem.product_id);
    await page.locator('[data-testid="tr-line-qty-0"]').fill("1");
    await page.locator('[data-testid="tr-notes"]').fill("E2E P16D transfert controle");

    const [createTrResp] = await Promise.all([
      page.waitForResponse(
        (r) => r.url().endsWith("/api/v1/transfers") && r.request().method() === "POST",
        { timeout: 10000 },
      ),
      page.locator('[data-testid="btn-submit-transfer"]').click(),
    ]);
    assert.equal(createTrResp.status(), 201, `Création transfert attendu 201, reçu ${createTrResp.status()}`);
    const createdTr = await createTrResp.json();
    await page.locator(`[data-transfer-ref="${createdTr.reference}"]`).waitFor({ timeout: 10000 });

    await setTheme(page, "dark");
    await page.setViewportSize({ width: 768, height: 1024 });
    await dismissToasts(page);
    await page.waitForTimeout(150);
    await checkNoHorizontalOverflow(page, "p16d-transfers-dark-768");
    await page.screenshot({
      path: path.join(SCREENSHOTS_DIR, "stock-transfers-dark-768.png"),
      fullPage: false,
    });

    await page.setViewportSize({ width: 1440, height: 900 });
    await page
      .locator(`[data-transfer-ref="${createdTr.reference}"] [data-testid="btn-cancel-transfer"]`)
      .click();
    await page.locator('[data-testid="tr-cancel-reason"]').fill("E2E P16D annulation nettoyage");
    const [cancelTrResp] = await Promise.all([
      page.waitForResponse(
        (r) =>
          r.url().includes(`/api/v1/transfers/${createdTr.id}/cancel`) &&
          r.request().method() === "POST",
        { timeout: 10000 },
      ),
      page.locator('[data-testid="btn-submit-cancel-transfer"]').click(),
    ]);
    assert.equal(cancelTrResp.status(), 200, `Annulation transfert attendu 200, reçu ${cancelTrResp.status()}`);
    await page.locator('[data-testid="tr-cancel-reason"]').waitFor({
      state: "detached",
      timeout: 5000,
    });

    assert.equal(admin403.length, 0, `Requêtes 403 Admin: ${JSON.stringify(admin403)}`);
    const adminCsp = await page.evaluate(() => window.__cspViolations || []);
    assert.equal(adminCsp.length, 0, `Violations CSP Admin: ${JSON.stringify(adminCsp)}`);
    assert.equal(adminErrors.length, 0, `Erreurs Admin: ${JSON.stringify(adminErrors)}`);
    await adminCtx.close();

    // =========================================================================
    // PARCOURS 2 : Vendeur (niveaux & lots uniquement, sans CUMP, sans onglets/mutations, 0 HTTP 403)
    // =========================================================================
    const sellerErrors = [];
    const seller403 = [];
    const sellerPaths = [];
    const sellerCtx = await browser.newContext({ viewport: { width: 1440, height: 900 } });
    const sellerPage = await sellerCtx.newPage();
    await installCspObserver(sellerPage);
    attachGuards(sellerPage, "p16d-seller", sellerErrors, seller403, sellerPaths);

    await loginAs(sellerPage, baseUrl, SELLER_EMAIL, SELLER_PASSWORD);
    const sellerPathsBeforeMov = sellerPaths.length;
    await Promise.all([
      sellerPage.waitForResponse(
        (r) => r.url().includes("/api/v1/stock/levels") && r.status() === 200,
        { timeout: 15000 },
      ),
      sellerPage.locator('aside a[href="/movements"]').click(),
    ]);
    await sellerPage.locator('[data-testid="movements-page"]').waitFor({ timeout: 15000 });
    await sellerPage.locator("tbody tr.ui-table-row").first().waitFor({ timeout: 15000 });

    const sellerPageText = await sellerPage.locator('[data-testid="movements-page"]').innerText();
    assert(!/CUMP/i.test(sellerPageText), `CUMP interdit pour Vendeur: ${sellerPageText}`);
    assert.equal(await sellerPage.locator("#stock-mov-tab-movements").count(), 0);
    assert.equal(await sellerPage.locator("#stock-mov-tab-transfers").count(), 0);
    assert.equal(await sellerPage.locator('[data-testid="btn-open-adjustment"]').count(), 0);
    assert.equal(await sellerPage.locator('[data-testid="btn-open-output"]').count(), 0);
    assert.equal(await sellerPage.locator('[data-testid="btn-new-transfer"]').count(), 0);
    assert.equal(await sellerPage.locator('[data-testid="btn-export-movements-xlsx"]').count(), 0);

    await setTheme(sellerPage, "light");
    await sellerPage.waitForTimeout(150);
    await checkNoHorizontalOverflow(sellerPage, "p16d-seller-levels-light-1440");
    await sellerPage.screenshot({
      path: path.join(SCREENSHOTS_DIR, "stock-levels-seller-light-1440.png"),
      fullPage: false,
    });

    const sellerAfterPaths = sellerPaths.slice(sellerPathsBeforeMov);
    const forbiddenCalled = sellerAfterPaths.filter(
      (p) =>
        p.includes("/stock/movements") ||
        p.includes("/stock/adjustments") ||
        p.includes("/stock/outputs") ||
        p.includes("/transfers") ||
        p.includes("/reports/stock-movements.xlsx"),
    );
    assert.equal(
      forbiddenCalled.length,
      0,
      `Vendeur ne doit appeler aucune route admin/gestionnaire: ${JSON.stringify(forbiddenCalled)}`,
    );
    assert.equal(seller403.length, 0, `Requêtes 403 Vendeur: ${JSON.stringify(seller403)}`);
    const sellerCsp = await sellerPage.evaluate(() => window.__cspViolations || []);
    assert.equal(sellerCsp.length, 0, `Violations CSP Vendeur: ${JSON.stringify(sellerCsp)}`);
    assert.equal(sellerErrors.length, 0, `Erreurs Vendeur: ${JSON.stringify(sellerErrors)}`);
    await sellerCtx.close();

    console.log(
      `PASS : verify-p16d.mjs complet (niveaux, tiroir lots, ajustement +/-1, casse 201 + Idempotency-Key + compensation, mouvements + curseur + XLSX PK, transfert ${createdTr.reference} + annulation, Vendeur 0 CUMP & 0x403, 6 PNG).`,
    );
  } finally {
    await db.end().catch(() => {});
    await browser.close().catch(() => {});
    if (apiProc.exitCode === null) {
      apiProc.kill("SIGTERM");
    }
  }
}

main().catch((err) => {
  console.error("ECHEC verify-p16d:", err);
  process.exit(1);
});
