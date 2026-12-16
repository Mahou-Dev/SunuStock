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
const SCREENSHOTS_DIR = path.join(REPO_ROOT, "docs", "design", "screenshots", "lot-b-base");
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
  const tmpDist = fs.mkdtempSync(path.join(os.tmpdir(), "sunustock-b1-ds-"));
  let server;
  let browser;

  try {
    console.log("Compilation temporaire vitrine --features design-system ...");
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
    await page.waitForSelector('main[data-design-system="lot-b1"]', { timeout: 15000 });

    // 1. Marqueur présent dans le build dev --features design-system
    const marker = await page.getAttribute("main", "data-ds-marker");
    assert.equal(marker, "SUNUSTOCK_DEV_ONLY_DESIGN_SYSTEM_MARKER_B1");

    // 2. SkipLink visible au focus et cible #main-content
    await page.keyboard.press("Tab");
    const skipState = await page.evaluate(() => {
      const el = document.activeElement;
      const rect = el?.getBoundingClientRect();
      return {
        isSkip: el?.classList.contains("ui-skip-link") || false,
        href: el?.getAttribute("href"),
        top: rect ? rect.top : -999,
      };
    });
    assert.equal(skipState.isSkip, true, "Le premier Tab doit focaliser SkipLink");
    assert.equal(skipState.href, "#main-content");
    assert.ok(skipState.top >= 0, `SkipLink doit être visible au focus (top=${skipState.top})`);
    await page.keyboard.press("Enter");
    const activeAfterSkip = await page.evaluate(() => document.activeElement?.id);
    assert.equal(activeAfterSkip, "main-content");

    // 3. Button loading : zéro saut de largeur (< 0.5 px)
    const testBtn = page.locator('[data-testid="ds-loading-wrap"] button.ui-btn');
    const idleBox = await testBtn.boundingBox();
    assert.ok(idleBox && idleBox.width > 30);
    await testBtn.click();
    const loadingBusy = await testBtn.getAttribute("aria-busy");
    assert.equal(loadingBusy, "true");
    const loadBox = await testBtn.boundingBox();
    assert.ok(loadBox);
    assert.ok(
      Math.abs(loadBox.width - idleBox.width) < 0.5,
      `Largeur modifiée en loading: idle=${idleBox.width} loading=${loadBox.width}`,
    );

    // 4. StatusPill & Badge : jamais couleur seule
    const badgeAudit = await page.evaluate(() => {
      const items = [...document.querySelectorAll(".ui-badge")];
      return items.map((el) => ({
        text: (el.textContent || "").trim(),
        dotHidden: [...el.querySelectorAll(".ui-badge-dot")].every(
          (d) => d.getAttribute("aria-hidden") === "true",
        ),
      }));
    });
    assert.ok(badgeAudit.length >= 7);
    for (const item of badgeAudit) {
      assert.ok(item.text.length > 0, "Badge sans texte détecté");
      assert.equal(item.dotHidden, true, "Point indicateur doit être aria-hidden=true");
    }

    // 5. PasswordField : zéro jauge en SignIn, mention "Indicatif" en NewPassword
    const pwdAudit = await page.evaluate(() => {
      const meters = document.querySelectorAll(".ui-pwd-meter");
      const pwdInputs = [...document.querySelectorAll("input[autocomplete$='password']")].map((i) => ({
        ac: i.getAttribute("autocomplete"),
        describedBy: i.getAttribute("aria-describedby") || "",
      }));
      return {
        meterCount: meters.length,
        meterText: meters[0]?.textContent || "",
        pwdInputs,
      };
    });
    assert.equal(pwdAudit.meterCount, 1, "Une seule jauge (nouveau mot de passe uniquement)");
    assert.ok(
      pwdAudit.meterText.toLowerCase().includes("indicatif"),
      `Mention indicative manquante: ${pwdAudit.meterText}`,
    );
    const signInInput = pwdAudit.pwdInputs.find((i) => i.ac === "current-password");
    assert.ok(signInInput && !signInInput.describedBy.includes("-meter"));

    // 6. Clavier Tabs (ArrowRight saute désactivé, End, Home) + Switch (Space/Enter)
    const firstTab = page.locator('[role="tablist"]').first().locator('[role="tab"]').first();
    await firstTab.focus();
    await page.keyboard.press("ArrowRight");
    assert.equal(await page.locator('[role="tablist"]').first().locator('[role="tab"]').nth(1).getAttribute("aria-selected"), "true");
    await page.keyboard.press("End");
    assert.equal(await page.locator('[role="tablist"]').first().locator('[role="tab"]').nth(2).getAttribute("aria-selected"), "true");
    await page.keyboard.press("Home");
    assert.equal(await firstTab.getAttribute("aria-selected"), "true");
    await page.waitForFunction(() => document.activeElement?.id === "ds-mov-tabs-tab-all");

    const sw = page.locator('[role="switch"]').first();
    await sw.focus();
    const beforeSw = await sw.getAttribute("aria-checked");
    await page.keyboard.press("Space");
    assert.notEqual(await sw.getAttribute("aria-checked"), beforeSw);
    await page.keyboard.press("Enter");
    assert.equal(await sw.getAttribute("aria-checked"), beforeSw);

    // 7. :focus-visible sur Button, Input, Select, Switch, Tab
    for (const selector of [
      "button.ui-btn:not(:disabled)",
      "input.ui-input",
      "select.ui-select",
      '[role="switch"]',
      '[role="tab"][tabindex="0"]',
    ]) {
      const loc = page.locator(selector).first();
      await loc.focus();
      const outlineWidth = await loc.evaluate((el) => parseFloat(getComputedStyle(el).outlineWidth));
      assert.ok(outlineWidth >= 2, `Focus-visible trop fin (${outlineWidth}px) sur ${selector}`);
    }

    // 8. prefers-reduced-motion: reduce
    await page.emulateMedia({ reducedMotion: "reduce" });
    const animDuration = await page.evaluate(() => {
      const skel = document.querySelector(".ui-skel");
      return skel ? getComputedStyle(skel).animationDuration : "0s";
    });
    assert.ok(
      animDuration === "0s" || parseFloat(animDuration) <= 0.001,
      `prefers-reduced-motion non respecté: animationDuration=${animDuration}`,
    );
    await page.emulateMedia({ reducedMotion: "no-preference" });

    // 9. forced-colors: active sur Button et Input
    await page.emulateMedia({ forcedColors: "active" });
    const forced = await page.evaluate(() => {
      const btn = document.querySelector("button.ui-btn:not(:disabled)");
      const inp = document.querySelector("input.ui-input");
      const bs = getComputedStyle(btn);
      const is = getComputedStyle(inp);
      return {
        btnBorderW: parseFloat(bs.borderTopWidth),
        btnBorderS: bs.borderTopStyle,
        inpBorderW: parseFloat(is.borderTopWidth),
        inpBorderS: is.borderTopStyle,
      };
    });
    assert.ok(forced.btnBorderW >= 1 && forced.btnBorderS === "solid");
    assert.ok(forced.inpBorderW >= 1 && forced.inpBorderS === "solid");
    await page.emulateMedia({ forcedColors: "none" });

    // 10. Zoom 200 % simulé (720×450 & 640×400) : aucun débordement horizontal
    for (const [w, h] of [
      [720, 450],
      [640, 400],
    ]) {
      await page.setViewportSize({ width: w, height: h });
      const overflow = await page.evaluate(
        () => document.documentElement.scrollWidth > window.innerWidth,
      );
      assert.equal(overflow, false, `Débordement horizontal détecté en zoom 200 % (${w}x${h})`);
    }

    // 11. Re-capture des 6 PNG de référence Lot B1 (360 / 768 / 1440 × light / dark)
    fs.mkdirSync(SCREENSHOTS_DIR, { recursive: true });
    for (const theme of ["light", "dark"]) {
      await page.goto(`${baseUrl}/design-system?theme=${theme}`, { waitUntil: "networkidle" });
      await page.waitForSelector('main[data-design-system="lot-b1"]', { timeout: 15000 });
      for (const [vw, vh] of [
        [360, 800],
        [768, 1024],
        [1440, 900],
      ]) {
        await page.setViewportSize({ width: vw, height: vh });
        await page.waitForTimeout(120);
        const overflow = await page.evaluate(
          () => document.documentElement.scrollWidth > window.innerWidth,
        );
        assert.equal(overflow, false, `Débordement sur ${theme} ${vw}x${vh}`);
        const outPath = path.join(SCREENSHOTS_DIR, `ui-base-${theme}-${vw}.png`);
        await page.screenshot({ path: outPath, fullPage: true });
      }
    }

    const cspCount = await page.evaluate(() => window.__cspViolations.length);
    assert.equal(cspCount, 0, "Violations CSP détectées sur /design-system");
    assert.deepEqual(errors, [], `Erreurs navigateur détectées: ${errors.join(" | ")}`);

    console.log(
      "PASS B1 a11y & captures : SkipLink, ARIA/clavier, Button loading, StatusPill, PasswordField, focus-visible, reduced-motion, forced-colors, zoom 200%, 6 PNG.",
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
