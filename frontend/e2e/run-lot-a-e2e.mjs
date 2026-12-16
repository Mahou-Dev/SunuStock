import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import fs from "node:fs";
import net from "node:net";
import path from "node:path";
import { fileURLToPath } from "node:url";
import pg from "pg";
import { chromium } from "playwright-core";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = path.resolve(__dirname, "../..");
const FRONTEND_DIST = path.join(REPO_ROOT, "frontend", "dist");
const ADMIN_EMAIL = process.env.E2E_ADMIN_EMAIL || "admin@sunustock.sn";
const ADMIN_PASSWORD = process.env.E2E_ADMIN_PASSWORD || "AdminSunuStock#2026";
const ALLOWED_STORAGE_KEYS = new Set(["sunustock.theme", "sunustock.density"]);

function loadDotEnvValue(key) {
  for (const filename of [".env", ".env.example"]) {
    const filePath = path.join(REPO_ROOT, filename);
    if (!fs.existsSync(filePath)) continue;
    const lines = fs.readFileSync(filePath, "utf8").split(/\r?\n/);
    for (const rawLine of lines) {
      const line = rawLine.trim();
      if (!line || line.startsWith("#")) continue;
      const eq = line.indexOf("=");
      if (eq === -1) continue;
      const k = line.slice(0, eq).trim();
      if (k !== key) continue;
      let val = line.slice(eq + 1).trim();
      if (
        (val.startsWith('"') && val.endsWith('"')) ||
        (val.startsWith("'") && val.endsWith("'"))
      ) {
        val = val.slice(1, -1);
      }
      return val;
    }
  }
  return undefined;
}

function resolveDatabaseUrl() {
  return (
    process.env.DATABASE_URL ||
    loadDotEnvValue("DATABASE_URL") ||
    "postgres://sunustock:sunustock_dev_password_change_me@127.0.0.1:5434/sunustock"
  );
}

function resolveApiBinary() {
  const candidates = [
    process.env.SUNUSTOCK_API_BIN,
    path.join(REPO_ROOT, "target", "debug", "sunustock-api"),
    path.join(REPO_ROOT, "target", "release", "sunustock-api"),
  ].filter(Boolean);
  for (const candidate of candidates) {
    if (fs.existsSync(candidate)) {
      return candidate;
    }
  }
  throw new Error(
    "Binaire sunustock-api introuvable. Exécutez `cargo build --bin sunustock-api` avant le test E2E.",
  );
}

function resolveChromeExecutable() {
  const candidates = [
    process.env.PLAYWRIGHT_CHROME_PATH,
    "/usr/bin/google-chrome",
    "/usr/bin/chromium",
    "/usr/bin/chromium-browser",
  ].filter(Boolean);
  for (const candidate of candidates) {
    if (fs.existsSync(candidate)) {
      return candidate;
    }
  }
  return undefined;
}

function allocateFreePort() {
  return new Promise((resolve, reject) => {
    const server = net.createServer();
    server.unref();
    server.on("error", reject);
    server.listen(0, "127.0.0.1", () => {
      const addr = server.address();
      if (!addr || typeof addr === "string") {
        server.close(() => reject(new Error("Port TCP éphémère invalide")));
        return;
      }
      const { port } = addr;
      server.close((err) => {
        if (err) reject(err);
        else resolve(port);
      });
    });
  });
}

async function waitForReady(baseUrl, child, logsBuffer, timeoutMs = 15000) {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    if (child.exitCode !== null) {
      throw new Error(
        `sunustock-api s'est arrêté prématurément (code ${child.exitCode}):\n${logsBuffer.join("")}`,
      );
    }
    try {
      const resp = await fetch(`${baseUrl}/ready`);
      if (resp.ok) {
        return;
      }
    } catch {
      // Serveur pas encore prêt sur la socket.
    }
    await new Promise((r) => setTimeout(r, 150));
  }
  throw new Error(`Timeout sur ${baseUrl}/ready :\n${logsBuffer.join("")}`);
}

async function maxAuditSeq(db) {
  const res = await db.query("SELECT COALESCE(MAX(seq), 0)::bigint AS seq FROM audit_log");
  return Number(res.rows[0].seq);
}

async function countAuditActionsSince(db, seqBefore, action) {
  const res = await db.query(
    "SELECT COUNT(*)::int AS total FROM audit_log WHERE seq > $1 AND action = $2",
    [seqBefore, action],
  );
  return res.rows[0].total;
}

function isExpectedHttpStatusConsoleError(msg) {
  const text = msg.text();
  const url = msg.location()?.url || "";
  if (!text.startsWith("Failed to load resource: the server responded with a status of ")) {
    return false;
  }
  const isAuthRefreshProbe =
    url.endsWith("/api/v1/auth/refresh") &&
    (text.includes("401 (Unauthorized)") || text.includes("403 (Forbidden)"));
  const isWarehousesReplayProbe =
    url.endsWith("/api/v1/warehouses") && text.includes("401 (Unauthorized)");
  return isAuthRefreshProbe || isWarehousesReplayProbe;
}

function instrumentPage(page, label, errors) {
  page.on("pageerror", (err) => {
    errors.push(`[${label}] pageerror: ${err.message}`);
  });
  page.on("console", (msg) => {
    if (msg.type() === "error" && !isExpectedHttpStatusConsoleError(msg)) {
      const url = msg.location()?.url || "";
      errors.push(`[${label}] console.error (${url}): ${msg.text()}`);
    }
  });
}

async function assertCleanSecurityAndStorage(page, label) {
  const cspViolations = await page.evaluate(() => window.__cspViolations || []);
  assert.equal(
    cspViolations.length,
    0,
    `[${label}] Violations CSP détectées : ${JSON.stringify(cspViolations)}`,
  );

  const storageAudit = await page.evaluate(() => {
    const local = {};
    for (let i = 0; i < window.localStorage.length; i += 1) {
      const k = window.localStorage.key(i);
      if (k !== null) local[k] = window.localStorage.getItem(k);
    }
    return {
      sessionLength: window.sessionStorage.length,
      local,
    };
  });

  assert.equal(
    storageAudit.sessionLength,
    0,
    `[${label}] sessionStorage doit rester vide`,
  );
  for (const [k, v] of Object.entries(storageAudit.local)) {
    assert.ok(
      ALLOWED_STORAGE_KEYS.has(k),
      `[${label}] Clé localStorage hors liste blanche : ${k}`,
    );
    const valStr = String(v || "");
    assert.ok(
      !valStr.includes("eyJ") && !valStr.includes("@"),
      `[${label}] Donnée sensible détectée dans localStorage[${k}]`,
    );
  }
}

async function main() {
  assert.ok(
    fs.existsSync(path.join(FRONTEND_DIST, "index.html")),
    "frontend/dist/index.html absent. Exécutez `(cd frontend && trunk build --release)`.",
  );

  const databaseUrl = resolveDatabaseUrl();
  const apiBin = resolveApiBinary();
  const chromePath = resolveChromeExecutable();
  const port = await allocateFreePort();
  const baseUrl = `http://127.0.0.1:${port}`;

  const db = new pg.Client({ connectionString: databaseUrl });
  await db.connect();

  let apiProc;
  let browser;
  const apiLogs = [];

  try {
    const adminCheck = await db.query(
      "SELECT id, is_active FROM users WHERE email = $1",
      [ADMIN_EMAIL],
    );
    assert.equal(
      adminCheck.rows.length,
      1,
      `Compte seed ${ADMIN_EMAIL} absent de PostgreSQL. Exécutez migrations + scripts/seed.sql.`,
    );
    assert.equal(adminCheck.rows[0].is_active, true, `${ADMIN_EMAIL} doit être actif`);
    await db.query(
      "UPDATE users SET failed_login_attempts = 0, locked_until = NULL WHERE email = $1",
      [ADMIN_EMAIL],
    );

    const apiEnv = {
      ...process.env,
      DATABASE_URL: databaseUrl,
      APP_HOST: "127.0.0.1",
      APP_PORT: String(port),
      APP_ENV: "development",
      COOKIE_SECURE: "false",
      AUTH_REFRESH_GRACE_SECONDS: "20",
      AUTH_RATE_LIMIT_PER_SECOND: "50",
      AUTH_RATE_LIMIT_BURST: "100",
      FRONTEND_DIST_DIR: FRONTEND_DIST,
      OPENAPI_ENABLED: "false",
      CORS_ALLOWED_ORIGINS: baseUrl,
      JWT_SECRET:
        process.env.JWT_SECRET && process.env.JWT_SECRET.length >= 32
          ? process.env.JWT_SECRET
          : "sunustock_e2e_test_jwt_secret_minimum_32_characters",
      RUST_LOG: "warn,sunustock_api=info",
    };

    apiProc = spawn(apiBin, [], {
      cwd: REPO_ROOT,
      env: apiEnv,
      stdio: ["ignore", "pipe", "pipe"],
    });
    apiProc.stdout.on("data", (chunk) => apiLogs.push(chunk.toString("utf8")));
    apiProc.stderr.on("data", (chunk) => apiLogs.push(chunk.toString("utf8")));

    await waitForReady(baseUrl, apiProc, apiLogs);

    browser = await chromium.launch({
      headless: true,
      ...(chromePath ? { executablePath: chromePath } : {}),
      args: ["--no-sandbox"],
    });

    const context = await browser.newContext();
    await context.addInitScript(() => {
      window.__cspViolations = [];
      window.addEventListener("securitypolicyviolation", (event) => {
        window.__cspViolations.push({
          violatedDirective: event.violatedDirective,
          blockedURI: event.blockedURI,
        });
      });
    });

    const browserErrors = [];
    const responses = [];
    context.on("response", (resp) => {
      responses.push({
        url: resp.url(),
        method: resp.request().method(),
        status: resp.status(),
        headers: resp.headers(),
      });
    });

    // -------------------------------------------------------------------------
    // Scénario 1 : En-têtes de sécurité, CSP sans 'unsafe-inline', WASM & boot externe
    // -------------------------------------------------------------------------
    const tab1 = await context.newPage();
    instrumentPage(tab1, "tab1", browserErrors);

    const docResponse = await tab1.goto(`${baseUrl}/`, { waitUntil: "domcontentloaded" });
    assert.ok(docResponse, "Réponse HTML manquante");
    assert.equal(docResponse.status(), 200);

    const docHeaders = docResponse.headers();
    const csp = docHeaders["content-security-policy"] || "";
    assert.ok(csp.includes("script-src 'self' 'wasm-unsafe-eval'"), `CSP inattendue: ${csp}`);
    assert.ok(!csp.includes("'unsafe-inline'"), `CSP ne doit pas contenir unsafe-inline: ${csp}`);
    assert.equal(docHeaders["x-content-type-options"], "nosniff");
    assert.equal(docHeaders["referrer-policy"], "strict-origin-when-cross-origin");
    assert.ok(
      (docHeaders["permissions-policy"] || "").includes("camera=(self)"),
      `Permissions-Policy inattendue: ${docHeaders["permissions-policy"]}`,
    );

    const dsResp = await fetch(`${baseUrl}/design-system`);
    assert.equal(dsResp.status, 404, "/design-system doit retourner 404 en production");
    assert.ok(
      (dsResp.headers.get("content-type") || "").includes("application/problem+json"),
      "404 /design-system doit être en application/problem+json",
    );
    await dsResp.arrayBuffer();

    await tab1.goto(`${baseUrl}/?view=design-system`, { waitUntil: "domcontentloaded" });
    await tab1.waitForSelector('main[data-app-mounted="true"]', { timeout: 10000 });
    const hasDesignSystem = await tab1.evaluate(() => ({
      hasAttr: Boolean(document.querySelector("[data-design-system]")),
      hasMarker: Boolean(document.querySelector("[data-ds-marker]")),
    }));
    assert.equal(hasDesignSystem.hasAttr, false, "?view=design-system ne doit rien monter en prod");
    assert.equal(hasDesignSystem.hasMarker, false, "Le marqueur vitrine doit être absent en prod");
    await tab1.goto(`${baseUrl}/`, { waitUntil: "domcontentloaded" });

    await tab1.waitForSelector('main[data-app-mounted="true"]', { timeout: 10000 });
    await tab1.waitForSelector('[data-testid="session-unauthenticated"]', { timeout: 10000 });

    const themeInitResp = responses.find((r) => r.url.endsWith("/theme-init.js"));
    const bootResp = responses.find((r) => /\/boot-[0-9a-f]{16}\.js$/.test(r.url));
    const wasmResp = responses.find((r) => /_bg\.wasm$/.test(r.url));
    assert.ok(themeInitResp && themeInitResp.status === 200, "/theme-init.js doit retourner 200");
    assert.ok(bootResp && bootResp.status === 200, "/boot-<hash>.js doit retourner 200");
    assert.ok(
      wasmResp &&
        wasmResp.status === 200 &&
        (wasmResp.headers["content-type"] || "").includes("application/wasm"),
      "Le binaire WASM doit retourner 200 application/wasm",
    );
    await assertCleanSecurityAndStorage(tab1, "scenario-1");
    console.log("PASS Scénario 1 : CSP stricte, en-têtes sécurité, boot externe et montage WASM");

    // -------------------------------------------------------------------------
    // Scénario 2 : Liste blanche localStorage, sessionStorage vide, persistance thème
    // -------------------------------------------------------------------------
    await tab1.click('[data-testid="btn-toggle-theme"]');
    await tab1.waitForFunction(
      () => document.documentElement.getAttribute("data-theme") === "dark",
    );
    await tab1.reload({ waitUntil: "domcontentloaded" });
    await tab1.waitForSelector('main[data-app-mounted="true"]', { timeout: 10000 });
    const themeAfterReload = await tab1.evaluate(() =>
      document.documentElement.getAttribute("data-theme"),
    );
    assert.equal(themeAfterReload, "dark");
    await assertCleanSecurityAndStorage(tab1, "scenario-2-dark");
    await tab1.click('[data-testid="btn-toggle-theme"]');
    console.log("PASS Scénario 2 : persistance thème et stockage navigateur sous liste blanche");

    // -------------------------------------------------------------------------
    // Scénario 3 : Connexion + 3 onglets simultanés = EXACTEMENT 1 POST /auth/refresh
    // -------------------------------------------------------------------------
    await tab1.fill("#login-email", ADMIN_EMAIL);
    await tab1.fill("#login-password", ADMIN_PASSWORD);
    await tab1.click('[data-testid="login-submit"]');
    await tab1.waitForSelector('main[data-session-state="authenticated"]', { timeout: 10000 });
    await assertCleanSecurityAndStorage(tab1, "scenario-3-post-login");

    // Ferme l'onglet initial pour qu'aucun onglet n'ait déjà le JWT en RAM :
    // les 3 nouveaux onglets démarrent à froid simultanément avec le seul cookie HttpOnly.
    await tab1.close();

    const seqBefore3Tabs = await maxAuditSeq(db);
    const respOffsetBefore3Tabs = responses.length;
    const coldTabs = await Promise.all([context.newPage(), context.newPage(), context.newPage()]);
    coldTabs.forEach((p, idx) => instrumentPage(p, `cold-tab-${idx + 1}`, browserErrors));

    await Promise.all(coldTabs.map((p) => p.goto(`${baseUrl}/`, { waitUntil: "domcontentloaded" })));
    await Promise.all(
      coldTabs.map((p) =>
        p.waitForSelector('main[data-session-state="authenticated"]', { timeout: 10000 }),
      ),
    );
    await new Promise((r) => setTimeout(r, 250));

    const refreshCalls3Tabs = responses
      .slice(respOffsetBefore3Tabs)
      .filter((r) => r.method === "POST" && r.url.endsWith("/api/v1/auth/refresh"));
    assert.equal(
      refreshCalls3Tabs.length,
      1,
      `Attendu exactement 1 POST /api/v1/auth/refresh sur 3 onglets, observé ${refreshCalls3Tabs.length}`,
    );
    assert.equal(refreshCalls3Tabs[0].status, 200);

    const reuse3Tabs = await countAuditActionsSince(db, seqBefore3Tabs, "auth.refresh.reuse_detected");
    const grace3Tabs = await countAuditActionsSince(db, seqBefore3Tabs, "auth.refresh.grace_accepted");
    assert.equal(reuse3Tabs, 0, "Aucune révocation de famille ne doit se produire");
    assert.ok(grace3Tabs <= 1, `Au plus 1 grâce attendue, observé ${grace3Tabs}`);
    for (const [idx, p] of coldTabs.entries()) {
      await assertCleanSecurityAndStorage(p, `scenario-3-tab-${idx + 1}`);
    }
    console.log(
      `PASS Scénario 3 : 3 onglets simultanés -> ${refreshCalls3Tabs.length} refresh réseau, grace=${grace3Tabs}, reuse=${reuse3Tabs}`,
    );

    // -------------------------------------------------------------------------
    // Scénario 4 : Rejeu unique 401 sur /api/v1/warehouses + rejet CSRF 403 (onglet isolé)
    // -------------------------------------------------------------------------
    await Promise.all([coldTabs[1].close(), coldTabs[2].close()]);
    const isolatedTab = coldTabs[0];

    const replayEvents = [];
    const replayListener = (resp) => {
      if (resp.url().includes("/api/v1/")) {
        replayEvents.push({
          method: resp.request().method(),
          path: new URL(resp.url()).pathname,
          status: resp.status(),
        });
      }
    };
    isolatedTab.on("response", replayListener);

    let firstWhCall = true;
    await isolatedTab.route("**/api/v1/warehouses", async (route) => {
      if (firstWhCall) {
        firstWhCall = false;
        await route.fulfill({
          status: 401,
          contentType: "application/problem+json",
          body: JSON.stringify({
            type: "about:blank",
            title: "Non autorisé",
            status: 401,
            detail: "Jeton d'accès expiré (simulation E2E 401).",
          }),
        });
        return;
      }
      await route.continue();
    });

    await isolatedTab.waitForSelector('[data-testid="btn-refresh-warehouses"]', { timeout: 10000 });
    await isolatedTab.click('[data-testid="btn-refresh-warehouses"]');
    await isolatedTab.waitForFunction(
      () => {
        const list = document.querySelector('[data-testid="workspace-warehouse-list"]');
        return Boolean(list && list.querySelectorAll("li").length > 0);
      },
      null,
      { timeout: 10000 },
    );
    await isolatedTab.waitForFunction(
      () => {
        const btn = document.querySelector('[data-testid="btn-refresh-warehouses"]');
        return Boolean(btn && !btn.hasAttribute("disabled"));
      },
      null,
      { timeout: 10000 },
    );
    await isolatedTab.unroute("**/api/v1/warehouses");
    isolatedTab.off("response", replayListener);

    const wh401 = replayEvents.findIndex((e) => e.path === "/api/v1/warehouses" && e.status === 401);
    const refresh200 = replayEvents.findIndex(
      (e, i) => i > wh401 && e.path === "/api/v1/auth/refresh" && e.status === 200,
    );
    const wh200 = replayEvents.findIndex(
      (e, i) => i > refresh200 && e.path === "/api/v1/warehouses" && e.status === 200,
    );
    assert.ok(
      wh401 !== -1 && refresh200 !== -1 && wh200 !== -1,
      `Séquence 401 -> refresh -> rejeu 200 inattendue : ${JSON.stringify(replayEvents)}`,
    );

    const csrfProbe = await isolatedTab.evaluate(async () => {
      const resp = await fetch("/api/v1/auth/refresh", {
        method: "POST",
        credentials: "same-origin",
        headers: { "Content-Type": "application/json" },
        body: "{}",
      });
      return {
        status: resp.status,
        body: await resp.json(),
      };
    });
    assert.equal(csrfProbe.status, 403);
    assert.ok(
      String(csrfProbe.body?.detail || "").includes("Protection anti-CSRF"),
      `Détail CSRF 403 inattendu : ${JSON.stringify(csrfProbe)}`,
    );
    console.log("PASS Scénario 4 : rejeu unique 401 (/api/v1/warehouses) et rejet CSRF 403");

    // -------------------------------------------------------------------------
    // Scénario 5 : Repli sans navigator.locks (BroadcastChannel + grâce API)
    // -------------------------------------------------------------------------
    await isolatedTab.close();

    const fallbackCtx = await browser.newContext({
      storageState: await context.storageState(),
    });
    await fallbackCtx.addInitScript(() => {
      window.__cspViolations = [];
      window.addEventListener("securitypolicyviolation", (event) => {
        window.__cspViolations.push({
          violatedDirective: event.violatedDirective,
          blockedURI: event.blockedURI,
        });
      });
      Object.defineProperty(Navigator.prototype, "locks", {
        value: undefined,
        configurable: true,
      });
    });

    const seqBeforeFallback = await maxAuditSeq(db);
    const fbTabs = await Promise.all([fallbackCtx.newPage(), fallbackCtx.newPage()]);
    fbTabs.forEach((p, idx) => instrumentPage(p, `fallback-tab-${idx + 1}`, browserErrors));

    await Promise.all(fbTabs.map((p) => p.goto(`${baseUrl}/`, { waitUntil: "domcontentloaded" })));
    await Promise.all(
      fbTabs.map((p) =>
        p.waitForSelector('main[data-session-state="authenticated"]', { timeout: 10000 }),
      ),
    );
    const reuseFallback = await countAuditActionsSince(
      db,
      seqBeforeFallback,
      "auth.refresh.reuse_detected",
    );
    assert.equal(reuseFallback, 0, "Le repli sans navigator.locks ne doit pas révoquer la famille");
    console.log("PASS Scénario 5 : repli sans navigator.locks opérationnel (0 reuse_detected)");

    // -------------------------------------------------------------------------
    // Scénario 6 : Propagation déconnexion inter-onglets (< 3 s)
    // -------------------------------------------------------------------------
    const seqBeforeLogout = await maxAuditSeq(db);
    const logoutStart = Date.now();
    await fbTabs[0].click('[data-testid="btn-logout"]');
    await Promise.all([
      fbTabs[0].waitForSelector('main[data-session-state="unauthenticated"]', { timeout: 3000 }),
      fbTabs[1].waitForSelector('main[data-session-state="unauthenticated"]', { timeout: 3000 }),
    ]);
    const logoutElapsedMs = Date.now() - logoutStart;
    assert.ok(logoutElapsedMs < 3000, `Propagation déconnexion trop lente : ${logoutElapsedMs} ms`);
    const logoutAudits = await countAuditActionsSince(db, seqBeforeLogout, "auth.logout");
    assert.ok(logoutAudits >= 1, "auth.logout attendu dans audit_log");

    for (const [idx, p] of fbTabs.entries()) {
      await assertCleanSecurityAndStorage(p, `scenario-6-tab-${idx + 1}`);
    }
    await fallbackCtx.close();
    await context.close();

    assert.equal(
      browserErrors.length,
      0,
      `Erreurs console/page inattendues :\n${browserErrors.join("\n")}`,
    );
    console.log("PASS Scénario 6 : déconnexion propagée inter-onglets en " + logoutElapsedMs + " ms");
    console.log("SUCCÈS COMPLET : 6/6 scénarios E2E Lot A validés.");
  } catch (err) {
    if (browser) {
      try {
        const contexts = browser.contexts();
        for (const ctx of contexts) {
          for (const [idx, page] of ctx.pages().entries()) {
            const snap = await page
              .evaluate(() => ({
                sessionState:
                  document.querySelector("main")?.getAttribute("data-session-state") || null,
                authError:
                  document.querySelector('[data-testid="auth-error"]')?.textContent || null,
                diag:
                  document.querySelector('[data-testid="diagnostic-output"]')?.textContent || null,
              }))
              .catch(() => null);
            console.error(`PAGE SNAPSHOT [${idx}]:`, JSON.stringify(snap));
          }
        }
      } catch {
        // Ignoré lors du diagnostic
      }
    }
    if (apiLogs.length > 0) {
      console.error("API LOGS TAIL:\n" + apiLogs.slice(-30).join(""));
    }
    throw err;
  } finally {
    if (browser) {
      await browser.close().catch(() => {});
    }
    if (apiProc && apiProc.exitCode === null) {
      apiProc.kill("SIGTERM");
      await new Promise((resolve) => {
        const timer = setTimeout(() => {
          apiProc.kill("SIGKILL");
          resolve();
        }, 4000);
        apiProc.once("exit", () => {
          clearTimeout(timer);
          resolve();
        });
      });
    }
    await db.end().catch(() => {});
  }
}

main().catch((err) => {
  console.error("E2E LOT A ÉCHEC :", err);
  process.exitCode = 1;
});
