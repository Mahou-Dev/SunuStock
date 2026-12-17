import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import fs from "node:fs";
import http from "node:http";
import net from "node:net";
import path from "node:path";
import { fileURLToPath } from "node:url";
import zlib from "node:zlib";
import { chromium } from "playwright-core";
import pg from "pg";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = path.resolve(__dirname, "../..");
const FRONTEND_DIST = path.join(REPO_ROOT, "frontend", "dist");
const SCREENSHOTS_DIR = path.join(REPO_ROOT, "docs", "design", "screenshots", "p16c");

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

function crc32(buf) {
  let crc = 0xffffffff;
  for (const byte of buf) {
    crc ^= byte;
    for (let i = 0; i < 8; i++) {
      crc = (crc >>> 1) ^ (crc & 1 ? 0xedb88320 : 0);
    }
  }
  return (crc ^ 0xffffffff) >>> 0;
}

function pngChunk(type, data) {
  const len = Buffer.alloc(4);
  len.writeUInt32BE(data.length, 0);
  const typeBuf = Buffer.from(type, "ascii");
  const crcBuf = Buffer.alloc(4);
  crcBuf.writeUInt32BE(crc32(Buffer.concat([typeBuf, data])), 0);
  return Buffer.concat([len, typeBuf, data, crcBuf]);
}

function buildValidPngBuffer() {
  const signature = Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]);
  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(16, 0);
  ihdr.writeUInt32BE(16, 4);
  ihdr[8] = 8; // bit depth
  ihdr[9] = 2; // RGB
  ihdr[10] = 0;
  ihdr[11] = 0;
  ihdr[12] = 0;

  const rawRows = [];
  for (let y = 0; y < 16; y++) {
    rawRows.push(0); // filter type 0
    for (let x = 0; x < 16; x++) {
      // Vert mangrove (#134E4A) & ocre (#D97706)
      if (x >= 4 && x < 12 && y >= 4 && y < 12) {
        rawRows.push(0xd9, 0x77, 0x06);
      } else {
        rawRows.push(0x13, 0x4e, 0x4a);
      }
    }
  }
  const idat = zlib.deflateSync(Buffer.from(rawRows));
  return Buffer.concat([
    signature,
    pngChunk("IHDR", ihdr),
    pngChunk("IDAT", idat),
    pngChunk("IEND", Buffer.alloc(0)),
  ]);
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
    `[${label}] Débordement horizontal : scrollWidth=${scrollWidth} > clientWidth=${clientWidth}`,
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
      JWT_SECRET: "sunustock_p16c_e2e_jwt_secret_minimum_32_chars",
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

  let createdProductId = null;

  try {
    await waitForReady(baseUrl, childLogs, apiProc);

    // =========================================================================
    // PARCOURS 1 : Admin (CRUD, tri, pagination, filtres, photo Blob + Upload, archive/restore)
    // =========================================================================
    const adminErrors = [];
    const admin403 = [];
    const adminCtx = await browser.newContext({ viewport: { width: 1440, height: 900 } });
    const page = await adminCtx.newPage();
    await installCspObserver(page);
    attachGuards(page, "p16c-admin", adminErrors, admin403);

    await loginAs(page, baseUrl, ADMIN_EMAIL, ADMIN_PASSWORD);
    await page.locator('aside a[href="/products"]').click();
    await page.locator('[data-testid="products-page"]').waitFor({ timeout: 15000 });
    await page.locator('[data-testid="btn-open-product"]').first().waitFor({ timeout: 15000 });

    assert.equal(await page.locator('[data-testid="btn-new-product"]').count(), 1);
    assert.equal(await page.locator('[data-testid="products-filter-archived"]').count(), 1);
    const headerText = await page.locator("thead").innerText();
    assert(/CUMP/i.test(headerText), `Colonne CUMP attendue côté Admin, reçu: ${headerText}`);

    await setTheme(page, "light");
    await page.waitForTimeout(120);
    await checkNoHorizontalOverflow(page, "p16c-admin-light-1440");
    await page.screenshot({
      path: path.join(SCREENSHOTS_DIR, "products-admin-light-1440.png"),
      fullPage: false,
    });

    await setTheme(page, "dark");
    await page.waitForTimeout(120);
    await checkNoHorizontalOverflow(page, "p16c-admin-dark-1440");
    await page.screenshot({
      path: path.join(SCREENSHOTS_DIR, "products-admin-dark-1440.png"),
      fullPage: false,
    });

    await setTheme(page, "light");
    await page.setViewportSize({ width: 360, height: 800 });
    await page.waitForTimeout(150);
    await checkNoHorizontalOverflow(page, "p16c-admin-light-360");
    await page.screenshot({
      path: path.join(SCREENSHOTS_DIR, "products-admin-light-360.png"),
      fullPage: false,
    });

    await page.setViewportSize({ width: 1440, height: 900 });
    await page.waitForTimeout(120);

    // Tri serveur par Prix TTC
    await Promise.all([
      page.waitForResponse(
        (resp) =>
          resp.url().includes("/api/v1/products") &&
          resp.url().includes("sort=price") &&
          resp.status() === 200,
        { timeout: 10000 },
      ),
      page.locator('button.ui-table-sort-btn:has-text("Prix TTC")').click(),
    ]);

    // Pagination curseur si > 20 articles
    const nextBtn = page.locator('nav[aria-label="Pagination du tableau"] button:has-text("Suivant")');
    if ((await nextBtn.count()) > 0 && (await nextBtn.isEnabled())) {
      await Promise.all([
        page.waitForResponse(
          (resp) =>
            resp.url().includes("/api/v1/products") &&
            resp.url().includes("cursor=") &&
            resp.status() === 200,
          { timeout: 10000 },
        ),
        nextBtn.click(),
      ]);
      await page.locator('.ui-table-page-summary:has-text("Page 2")').waitFor({ timeout: 5000 });
      await page.locator('nav[aria-label="Pagination du tableau"] button:has-text("Précédent")').click();
      await page.locator('.ui-table-page-summary:has-text("Page 1")').waitFor({ timeout: 5000 });
    }

    // Filtres catégorie / statut puis réinitialisation
    const firstCatVal = await page
      .locator('[data-testid="products-filter-category"] option')
      .nth(1)
      .getAttribute("value");
    if (firstCatVal) {
      await Promise.all([
        page.waitForResponse(
          (resp) =>
            resp.url().includes("/api/v1/products") &&
            resp.url().includes(`category_id=${firstCatVal}`) &&
            resp.status() === 200,
          { timeout: 10000 },
        ),
        page.locator('[data-testid="products-filter-category"]').selectOption(firstCatVal),
      ]);
      await Promise.all([
        page.waitForResponse(
          (resp) => resp.url().includes("/api/v1/products") && resp.status() === 200,
          { timeout: 10000 },
        ),
        page.locator('[data-testid="products-filter-category"]').selectOption(""),
      ]);
    }

    // Création produit via modale
    const suffix = Date.now().toString().slice(-6);
    const testSku = `SKU-P16C-${suffix}`;
    const testName = `Vis inox E2E ${suffix}`;
    await page.locator('[data-testid="btn-new-product"]').click();
    await page.locator('[data-testid="product-form-name"]').waitFor({ timeout: 5000 });
    await page.screenshot({
      path: path.join(SCREENSHOTS_DIR, "products-create-dialog-1440.png"),
      fullPage: false,
    });

    await page.locator('[data-testid="product-form-name"]').fill(testName);
    await page.locator('[data-testid="product-form-sku"]').fill(testSku);
    await page.locator('[data-testid="product-form-price"]').fill("4500");
    await page.locator('[data-testid="product-form-cump"]').fill("3800");
    await page.locator('[data-testid="product-form-threshold"]').fill("5");
    await page.locator('[data-testid="product-form-desc"]').fill("Article de test P16C");

    const [createResp] = await Promise.all([
      page.waitForResponse(
        (resp) => resp.url().endsWith("/api/v1/products") && resp.request().method() === "POST",
        { timeout: 15000 },
      ),
      page.locator('[data-testid="btn-save-product"]').click(),
    ]);
    assert.equal(createResp.status(), 201, `POST /products HTTP ${createResp.status()}`);
    const createdBody = await createResp.json();
    createdProductId = createdBody.id;

    // Recherche par SKU et ouverture du tiroir
    await Promise.all([
      page.waitForResponse(
        (resp) =>
          resp.url().includes("/api/v1/products") &&
          resp.url().includes(encodeURIComponent(testSku)) &&
          resp.status() === 200,
        { timeout: 10000 },
      ),
      page.locator("#products-search").fill(testSku),
    ]);
    await page.locator(`tr:has-text("${testName}") [data-testid="btn-open-product"]`).click();
    await page.locator('[data-testid="product-detail-drawer"]').waitFor({ timeout: 5000 });
    await page.locator('[data-testid="drawer-cump"]').waitFor({ timeout: 5000 });

    // Édition PATCH
    await page.locator('[data-testid="btn-edit-product"]').click();
    await page.locator('[data-testid="product-form-price"]').fill("4800");
    const [patchResp] = await Promise.all([
      page.waitForResponse(
        (resp) =>
          resp.url().endsWith(`/api/v1/products/${createdProductId}`) &&
          resp.request().method() === "PATCH",
        { timeout: 10000 },
      ),
      page.locator('[data-testid="btn-save-product"]').click(),
    ]);
    assert.equal(patchResp.status(), 200, `PATCH /products/{id} HTTP ${patchResp.status()}`);

    // Upload photo PNG -> PUT 200 + GET /photo 200 + Blob URL
    const pngBuffer = buildValidPngBuffer();
    const [putPhotoResp, getPhotoResp] = await Promise.all([
      page.waitForResponse(
        (resp) =>
          resp.url().endsWith(`/api/v1/products/${createdProductId}/photo`) &&
          resp.request().method() === "PUT",
        { timeout: 15000 },
      ),
      page.waitForResponse(
        (resp) =>
          resp.url().endsWith(`/api/v1/products/${createdProductId}/photo`) &&
          resp.request().method() === "GET",
        { timeout: 15000 },
      ),
      page.locator('[data-testid="product-photo-input"]').setInputFiles({
        name: "e2e-photo.png",
        mimeType: "image/png",
        buffer: pngBuffer,
      }),
    ]);
    assert.equal(putPhotoResp.status(), 200, `PUT /photo HTTP ${putPhotoResp.status()}`);
    assert.equal(getPhotoResp.status(), 200, `GET /photo HTTP ${getPhotoResp.status()}`);

    const imgLoc = page.locator('[data-testid="product-photo-img"]');
    await imgLoc.waitFor({ timeout: 10000 });
    await page.waitForFunction(() => {
      const img = document.querySelector('[data-testid="product-photo-img"]');
      return img && img.src.startsWith("blob:") && img.complete && img.naturalWidth > 0;
    });
    await page.screenshot({
      path: path.join(SCREENSHOTS_DIR, "products-drawer-photo-1440.png"),
      fullPage: false,
    });

    // Suppression photo -> DELETE 204
    const [delPhotoResp] = await Promise.all([
      page.waitForResponse(
        (resp) =>
          resp.url().endsWith(`/api/v1/products/${createdProductId}/photo`) &&
          resp.request().method() === "DELETE",
        { timeout: 10000 },
      ),
      page.locator('[data-testid="btn-delete-photo"]').click(),
    ]);
    assert.equal(delPhotoResp.status(), 204, `DELETE /photo HTTP ${delPhotoResp.status()}`);
    await page.locator('[data-testid="product-photo-empty"]').waitFor({ timeout: 5000 });

    // Archivage + filtre Archivés + Restauration
    await page.locator('[data-testid="btn-archive-product"]').click();
    const [archResp] = await Promise.all([
      page.waitForResponse(
        (resp) =>
          resp.url().endsWith(`/api/v1/products/${createdProductId}/archive`) &&
          resp.request().method() === "POST",
        { timeout: 10000 },
      ),
      page.locator('.ui-dialog button:has-text("Confirmer")').click(),
    ]);
    assert.equal(archResp.status(), 200, `POST /archive HTTP ${archResp.status()}`);

    await page.keyboard.press("Escape");
    await page.locator('[data-testid="product-detail-drawer"]').waitFor({
      state: "detached",
      timeout: 5000,
    });

    await Promise.all([
      page.waitForResponse(
        (resp) =>
          resp.url().includes("/api/v1/products") &&
          resp.url().includes("archived=true") &&
          resp.status() === 200,
        { timeout: 10000 },
      ),
      page.locator('[data-testid="products-filter-archived"]').selectOption("true"),
    ]);
    await page.locator(`tr:has-text("${testName}") [data-testid="btn-open-product"]`).click();
    await page.locator('[data-testid="product-detail-drawer"]').waitFor({ timeout: 5000 });
    await page.locator('[data-testid="btn-archive-product"]:has-text("Restaurer")').click();
    const [restResp] = await Promise.all([
      page.waitForResponse(
        (resp) =>
          resp.url().endsWith(`/api/v1/products/${createdProductId}/restore`) &&
          resp.request().method() === "POST",
        { timeout: 10000 },
      ),
      page.locator('.ui-dialog button:has-text("Confirmer")').click(),
    ]);
    assert.equal(restResp.status(), 200, `POST /restore HTTP ${restResp.status()}`);

    const adminCsp = await page.evaluate(() => window.__cspViolations || []);
    assert.equal(adminCsp.length, 0, `Violations CSP Admin: ${JSON.stringify(adminCsp)}`);
    assert.equal(adminErrors.length, 0, `Erreurs Admin: ${JSON.stringify(adminErrors)}`);
    await adminCtx.close();

    // =========================================================================
    // PARCOURS 2 : Vendeur (lecture seule, 0 CUMP, 0 écriture, 0 HTTP 403)
    // =========================================================================
    const sellerErrors = [];
    const seller403 = [];
    const sellerCtx = await browser.newContext({ viewport: { width: 1440, height: 900 } });
    const sellerPage = await sellerCtx.newPage();
    await installCspObserver(sellerPage);
    attachGuards(sellerPage, "p16c-seller", sellerErrors, seller403);

    await loginAs(sellerPage, baseUrl, SELLER_EMAIL, SELLER_PASSWORD);
    await sellerPage.locator('aside a[href="/products"]').click();
    await sellerPage.locator('[data-testid="products-page"]').waitFor({ timeout: 15000 });
    await sellerPage.locator('[data-testid="btn-open-product"]').first().waitFor({ timeout: 15000 });

    assert.equal(await sellerPage.locator('[data-testid="btn-new-product"]').count(), 0);
    assert.equal(await sellerPage.locator('[data-testid="products-filter-archived"]').count(), 0);
    const sellerPageTxt = await sellerPage.locator('[data-testid="products-page"]').innerText();
    assert(!/CUMP/i.test(sellerPageTxt), "CUMP interdit pour Vendeur sur /products");

    await setTheme(sellerPage, "light");
    await sellerPage.waitForTimeout(120);
    await checkNoHorizontalOverflow(sellerPage, "p16c-seller-light-1440");
    await sellerPage.screenshot({
      path: path.join(SCREENSHOTS_DIR, "products-seller-light-1440.png"),
      fullPage: false,
    });

    await Promise.all([
      sellerPage.waitForResponse(
        (resp) =>
          resp.url().includes("/api/v1/products") &&
          resp.url().includes(encodeURIComponent(testSku)) &&
          resp.status() === 200,
        { timeout: 10000 },
      ),
      sellerPage.locator("#products-search").fill(testSku),
    ]);
    await sellerPage.locator(`tr:has-text("${testName}") [data-testid="btn-open-product"]`).click();
    await sellerPage.locator('[data-testid="product-detail-drawer"]').waitFor({ timeout: 5000 });
    assert.equal(await sellerPage.locator('[data-testid="drawer-cump"]').count(), 0);
    assert.equal(await sellerPage.locator('[data-testid="product-photo-input"]').count(), 0);
    assert.equal(await sellerPage.locator('[data-testid="btn-edit-product"]').count(), 0);
    assert.equal(await sellerPage.locator('[data-testid="btn-archive-product"]').count(), 0);
    await sellerPage.keyboard.press("Escape");

    assert.equal(seller403.length, 0, `Requêtes 403 Vendeur: ${JSON.stringify(seller403)}`);
    const sellerCsp = await sellerPage.evaluate(() => window.__cspViolations || []);
    assert.equal(sellerCsp.length, 0, `Violations CSP Vendeur: ${JSON.stringify(sellerCsp)}`);
    assert.equal(sellerErrors.length, 0, `Erreurs Vendeur: ${JSON.stringify(sellerErrors)}`);
    await sellerCtx.close();

    console.log(
      `PASS : verify-p16c.mjs complet (CRUD SKU=${testSku}, tri, pagination, photo Blob PUT 200/GET 200/DELETE 204, archive/restore, Vendeur 0x403, 6 PNG).`,
    );
  } finally {
    if (createdProductId) {
      await db
        .query("DELETE FROM products WHERE id = $1", [createdProductId])
        .catch(async () => {
          await db.query(
            "UPDATE products SET is_archived = true, updated_at = NOW() WHERE id = $1",
            [createdProductId],
          );
        });
    }
    await db.end().catch(() => {});
    await browser.close().catch(() => {});
    if (apiProc.exitCode === null) {
      apiProc.kill("SIGTERM");
    }
  }
}

main().catch((err) => {
  console.error("ECHEC verify-p16c:", err);
  process.exit(1);
});
