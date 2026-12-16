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
const SCREENSHOTS_DIR = path.join(REPO_ROOT, "docs", "design", "screenshots", "p16b");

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
}

async function restoreSoldStock(baseUrl, createdSale) {
  if (!createdSale || !Array.isArray(createdSale.lines) || createdSale.lines.length === 0) {
    return;
  }
  const loginRes = await fetch(`${baseUrl}/api/v1/auth/login`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ email: ADMIN_EMAIL, password: ADMIN_PASSWORD }),
  });
  if (!loginRes.ok) {
    throw new Error(`Échec login Admin pour restauration stock: HTTP ${loginRes.status}`);
  }
  const tokens = await loginRes.json();
  for (const line of createdSale.lines) {
    const allocs =
      Array.isArray(line.allocations) && line.allocations.length > 0
        ? line.allocations
        : [{ batch_id: null, quantity_millis: line.quantity_millis }];
    for (const alloc of allocs) {
      const adjRes = await fetch(`${baseUrl}/api/v1/stock/adjustments`, {
        method: "POST",
        headers: {
          "Content-Type": "application/json",
          Authorization: `Bearer ${tokens.access_token}`,
        },
        body: JSON.stringify({
          product_id: line.product_id,
          warehouse_id: createdSale.warehouse_id,
          batch_id: alloc.batch_id ?? null,
          batch_number: null,
          expiry_date: null,
          quantity_delta_millis: alloc.quantity_millis,
          reason: "Restauration test E2E P16B",
        }),
      });
      if (!adjRes.ok) {
        throw new Error(
          `Échec restauration stock produit=${line.product_id}: HTTP ${adjRes.status} ${await adjRes.text()}`,
        );
      }
    }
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
      JWT_SECRET: "sunustock_p16b_e2e_jwt_secret_minimum_32_chars",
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

  let createdSale = null;

  try {
    await waitForReady(baseUrl, childLogs, apiProc);

    const runtimeErrors = [];
    const seller403 = [];

    const ctx = await browser.newContext({ viewport: { width: 1440, height: 900 } });
    const page = await ctx.newPage();
    await installCspObserver(page);
    attachGuards(page, "p16b-seller", runtimeErrors, seller403);

    // 1. Connexion Vendeur & navigation vers /pos
    await loginAs(page, baseUrl, SELLER_EMAIL, SELLER_PASSWORD);
    await page.locator('aside a[href="/pos"]').click();
    await page.locator('[data-testid="pos-page"]').waitFor({ timeout: 15000 });
    await page.locator('[data-testid="pos-sku-tile"]:not(:disabled)').first().waitFor({ timeout: 15000 });

    // Arbitrage 3 & RBAC : aucune vignette photo, aucun CUMP, 0 requête 403
    assert.equal(
      await page.locator('[data-testid="pos-sku-tile"] img').count(),
      0,
      "Aucune vignette <img> ne doit figurer sur les tuiles POS",
    );
    const posText = await page.locator('[data-testid="pos-page"]').innerText();
    assert(!/CUMP/i.test(posText), "CUMP interdit côté Vendeur");

    // Captures desktop clair, desktop sombre et tablette 768
    await setTheme(page, "light");
    await page.waitForTimeout(120);
    await checkNoHorizontalOverflow(page, "p16b-seller-light-1440");
    await page.screenshot({
      path: path.join(SCREENSHOTS_DIR, "pos-seller-light-1440.png"),
      fullPage: false,
    });

    await setTheme(page, "dark");
    await page.waitForTimeout(120);
    await page.screenshot({
      path: path.join(SCREENSHOTS_DIR, "pos-seller-dark-1440.png"),
      fullPage: false,
    });
    await setTheme(page, "light");

    await page.setViewportSize({ width: 768, height: 1024 });
    await page.waitForTimeout(120);
    await checkNoHorizontalOverflow(page, "p16b-seller-light-768");
    await page.screenshot({
      path: path.join(SCREENSHOTS_DIR, "pos-seller-light-768.png"),
      fullPage: false,
    });
    await page.setViewportSize({ width: 1440, height: 900 });

    // 2. Recherche texte + scan EAN-13 réel du seed
    const scannedTile = await page.locator('[data-testid="pos-sku-tile"]:not(:disabled)').evaluateAll((els) => {
      for (const el of els) {
        const barcode = (el.getAttribute("data-barcode") || "").trim();
        const productId = (el.getAttribute("data-product-id") || "").trim();
        const name = el.querySelector(".pos-sku-name")?.textContent?.trim() || "";
        if (barcode.length >= 8) {
          return { productId, barcode, name };
        }
      }
      return null;
    });
    assert(scannedTile, "Au moins un article actif avec code-barres attendu en boutique vendeur");

    const word = scannedTile.name.split(/\s+/)[0] || "Ciment";
    await page.locator("#pos-search").fill(word);
    await page.waitForTimeout(380);
    assert(
      (await page.locator('[data-testid="pos-sku-tile"]').count()) >= 1,
      `La recherche texte '${word}' doit retourner au moins un article`,
    );
    await page.locator("#pos-search").fill("");
    await page.waitForTimeout(380);

    await page.locator("#pos-search").fill(scannedTile.barcode);
    await page.locator("#pos-search").press("Enter");
    await page.locator('[data-testid="pos-cart-line"]').first().waitFor({ timeout: 10000 });
    const fbText = await page.locator('[data-testid="pos-feedback"]').innerText();
    assert(fbText.includes("Ajouté par scan"), `Feedback scan attendu, reçu: ${fbText}`);
    assert.equal(await page.locator("#pos-search").inputValue(), "", "#pos-search doit être vidé après scan");

    // 3. Steppers + remise 5% (plafonnée à 10% pour le Vendeur)
    await page.locator('[data-testid="pos-qty-inc"]').first().click();
    assert.equal(await page.locator('[data-testid="pos-line-qty"]').first().innerText(), "2");
    await page.locator('[data-testid="pos-qty-dec"]').first().click();
    assert.equal(await page.locator('[data-testid="pos-line-qty"]').first().innerText(), "1");

    const discountVals = await page
      .locator('[data-testid="pos-line-discount"] option')
      .evaluateAll((opts) => opts.map((o) => Number(o.value)));
    assert(
      discountVals.length >= 2 && discountVals.every((v) => v <= 1000),
      `Plafond remise Vendeur <= 10% (1000 bps) violé: ${JSON.stringify(discountVals)}`,
    );
    await page.locator('[data-testid="pos-line-discount"]').first().selectOption("500");
    await page.locator('[data-testid="pos-cart-discount"]').waitFor({ timeout: 5000 });

    // 4. Mobile 360px : cibles tactiles, dock visible sur Articles et masqué sur Ticket
    await page.setViewportSize({ width: 360, height: 800 });
    await page.waitForTimeout(150);
    await checkNoHorizontalOverflow(page, "p16b-seller-light-360-catalog");
    await page.locator('[data-testid="pos-mobile-dock"]').waitFor({ timeout: 5000 });
    assert((await page.locator("nav.ui-bottom-nav").count()) >= 1, "Bottom nav visible sur onglet Articles");

    const touchHeights = await page.evaluate(() => ({
      search: document.querySelector("#pos-search")?.getBoundingClientRect().height || 0,
      cat: document.querySelector(".pos-cat-btn")?.getBoundingClientRect().height || 0,
      tile: document.querySelector(".pos-sku-tile")?.getBoundingClientRect().height || 0,
      tab: document.querySelector(".pos-tab-btn")?.getBoundingClientRect().height || 0,
    }));
    assert(touchHeights.search >= 48, `Hauteur #pos-search ${touchHeights.search} < 48`);
    assert(touchHeights.cat >= 48, `Hauteur .pos-cat-btn ${touchHeights.cat} < 48`);
    assert(touchHeights.tile >= 96, `Hauteur .pos-sku-tile ${touchHeights.tile} < 96`);
    assert(touchHeights.tab >= 48, `Hauteur .pos-tab-btn ${touchHeights.tab} < 48`);

    await page.screenshot({
      path: path.join(SCREENSHOTS_DIR, "pos-seller-light-360-catalog.png"),
      fullPage: false,
    });

    await page.locator('[data-testid="pos-mobile-tab-cart"]').click();
    await page.waitForTimeout(150);
    assert.equal(await page.locator('[data-testid="pos-mobile-dock"]').count(), 0, "Dock mobile masqué sur Ticket");
    assert.equal(await page.locator("nav.ui-bottom-nav").count(), 0, "Bottom nav AppShell masquée sur Ticket");
    const cartHeights = await page.evaluate(() => ({
      stepper: document.querySelector(".pos-stepper-btn")?.getBoundingClientRect().height || 0,
      remove: document.querySelector(".pos-cart-remove-btn")?.getBoundingClientRect().height || 0,
    }));
    assert(cartHeights.stepper >= 48, `Hauteur stepper ${cartHeights.stepper} < 48`);
    assert(cartHeights.remove >= 44, `Hauteur supprimer ${cartHeights.remove} < 44`);
    await checkNoHorizontalOverflow(page, "p16b-seller-light-360-ticket");
    await page.screenshot({
      path: path.join(SCREENSHOTS_DIR, "pos-seller-light-360-ticket.png"),
      fullPage: false,
    });

    await page.locator('[data-testid="pos-mobile-tab-catalog"]').click();
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.waitForTimeout(120);

    // 5. Feuille d'encaissement Option (a), Wave note, rendu monnaie et vente réelle idempotente
    await page.locator('[data-testid="pos-open-checkout"]').click();
    await page.locator('[data-testid="pos-checkout-step"]').waitFor({ timeout: 5000 });
    assert.equal(await page.locator(".pos-pay-option").count(), 3, "Exactement 3 modes attendus");
    assert.equal(await page.locator("#client-phone").count(), 0, "#client-phone interdit");
    assert.equal(await page.locator('[data-pay="card"]').count(), 0, "Mode Carte interdit");

    await page.locator('[data-pay="wave"]').click();
    const waveNote = await page.locator("#recorded-pay-note").innerText();
    assert(waveNote.includes("Mode enregistré en caisse uniquement"), `Note Wave inattendue: ${waveNote}`);
    await page.screenshot({
      path: path.join(SCREENSHOTS_DIR, "pos-checkout-wave-1440.png"),
      fullPage: false,
    });

    await page.locator('[data-pay="cash"]').click();
    const sheetTotalTxt = await page.locator('[data-testid="pos-sheet-total"] span').first().innerText();
    const totalFcfa = Number(sheetTotalTxt.replace(/[^\d]/g, ""));
    assert(totalFcfa > 0, `Total FCFA invalide: ${sheetTotalTxt}`);
    await page.locator('[data-testid="pos-cash-input"]').fill(String(totalFcfa + 1000));
    const changeTxt = await page.locator('[data-testid="pos-change-due"]').innerText();
    assert(
      changeTxt.replace(/[^\d]/g, "") === "1000",
      `Monnaie rendue attendue 1 000 FCFA, reçu: ${changeTxt}`,
    );

    const [saleReq, saleResp] = await Promise.all([
      page.waitForRequest(
        (req) => req.url().endsWith("/api/v1/stock/sales") && req.method() === "POST",
        { timeout: 15000 },
      ),
      page.waitForResponse(
        (resp) => resp.url().endsWith("/api/v1/stock/sales") && resp.request().method() === "POST",
        { timeout: 15000 },
      ),
      page.locator('[data-testid="pos-confirm-pay"]').click(),
    ]);

    const idemHeader = saleReq.headers()["idempotency-key"];
    assert(idemHeader && idemHeader.length >= 16, `Idempotency-Key manquante sur POST /stock/sales`);
    assert.equal(saleResp.status(), 201, `POST /stock/sales HTTP ${saleResp.status()}`);
    createdSale = await saleResp.json();

    await page.locator('[data-testid="pos-confirm-box"]').waitFor({ timeout: 10000 });
    const confirmTitle = await page.locator('[data-testid="pos-confirm-title"]').innerText();
    assert.equal(confirmTitle.trim(), "Vente enregistrée · Espèces");
    assert(!/paiement confirmé/i.test(confirmTitle), "Interdiction d'afficher 'paiement confirmé'");
    const receiptTxt = await page.locator('[data-testid="pos-confirm-receipt"]').innerText();
    assert(receiptTxt.includes("VNT-"), `Numéro de ticket VNT-... attendu, reçu: ${receiptTxt}`);

    await page.locator('[data-testid="pos-new-sale"]').click();
    await page.locator('[data-testid="pos-cart-empty"]').waitFor({ timeout: 5000 });

    assert.equal(seller403.length, 0, `Requêtes 403 inattendues: ${JSON.stringify(seller403)}`);
    const csp = await page.evaluate(() => window.__cspViolations || []);
    assert.equal(csp.length, 0, `Violations CSP: ${JSON.stringify(csp)}`);
    assert.equal(runtimeErrors.length, 0, `Erreurs console/page: ${JSON.stringify(runtimeErrors)}`);

    await ctx.close();
    console.log(
      `PASS : verify-p16b.mjs complet (scan ${scannedTile.barcode}, Idempotency-Key=${idemHeader}, ticket ${createdSale.receipt_number}, 0x403, mobile 360/768/1440, 6 PNG).`,
    );
  } finally {
    await restoreSoldStock(baseUrl, createdSale).catch((e) => {
      console.error("Avertissement restauration stock E2E P16B:", e);
      process.exitCode = 1;
    });
    await db.end().catch(() => {});
    await browser.close().catch(() => {});
    if (apiProc.exitCode === null) {
      apiProc.kill("SIGTERM");
    }
  }
}

main().catch((err) => {
  console.error("ECHEC verify-p16b:", err);
  process.exit(1);
});
