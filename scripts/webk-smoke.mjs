// webk-smoke.mjs — canonical Web K connector browser smoke (scripts/webk-smoke.sh step 3).
// Logic ported from .nonstop/webk-smoke10.mjs: login phone + 12345 (JS-click
// on the phone-login link, real keys), open the Alice dialog with a REAL
// mouse down/up click at the Alice row element center (boundingBox, no
// hardcoded coordinates), focus the composer, type a unique message,
// Enter, assert it is visible. Screenshots go to spike-evidence/.
// Serves webk/dist via python http.server on WEBK_SMOKE_PORT (default 4189).
// Exits nonzero on any failed step. Run from the repo root via
// bun scripts/webk-smoke.mjs (after a VITE_CONNECTOR=tauri vite build).
import { chromium } from "playwright-core";
import { spawn } from "node:child_process";
import { mkdirSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const PORT = Number(process.env.WEBK_SMOKE_PORT || 4189);
const BASE = "http://127.0.0.1:" + PORT + "/";
const EVIDENCE = path.join(ROOT, "spike-evidence");
mkdirSync(EVIDENCE, { recursive: true });

const srv = spawn("python3", ["-m", "http.server", String(PORT), "--bind", "127.0.0.1"], {
  cwd: path.join(ROOT, "webk/dist"),
  stdio: "ignore",
});
async function waitUp() {
  for(let i = 0; i < 40; i++) {
    try {
      const r = await fetch(BASE);
      if(r.ok) return;
    } catch {}
    await new Promise((s) => setTimeout(s, 500));
  }
  throw new Error("no server on " + BASE);
}

const out = { steps: {} };
let failed = false;
let browser;
const bodyText = async (page) =>
  (await page.locator("body").innerText().catch(() => "")).slice(0, 1500).replace(/\n+/g, " | ");

try {
  await waitUp();
  browser = await chromium.launch({
    executablePath: process.env.WEBK_SMOKE_CHROME || "/usr/bin/google-chrome",
    args: ["--no-sandbox"],
  });
  const page = await browser.newPage({ viewport: { width: 1400, height: 900 } });
  page.setDefaultTimeout(20000);
  const logs = [];
  page.on("console", (m) => {
    const t = m.text();
    if(!/404|Failed to load resource/.test(t) && /sendMessage/.test(t)) {
      logs.push(m.type() + ": " + t.slice(0, 250));
    }
  });
  await page.goto(BASE, { waitUntil: "domcontentloaded" });
  // Phone login: JS-click the phone link when it is shown (QR-default
  // builds). The connector tauri build seeds the phone form directly
  // (webk/src/config/state.ts authStateSignIn under VITE_CONNECTOR=tauri),
  // so there the link is absent and the form is already up — typing
  // below proceeds either way. JS click is proven sufficient here.
  try {
    await page.getByText(/LOG IN BY PHONE NUMBER/i).first().waitFor({ timeout: 5000 });
    await page.evaluate(() => {
      const els = [...document.querySelectorAll("*")].filter((e) => /LOG IN BY PHONE/i.test(e.textContent || ""));
      const leaf = els[els.length - 1];
      (leaf.closest("button,a,[role=button]") || leaf).click();
    });
    await page.waitForTimeout(1500);
  } catch {}
  await page.keyboard.type("+15550001234");
  await page.keyboard.press("Enter");
  await page.waitForTimeout(2500);
  await page.keyboard.type("12345");
  await page.keyboard.press("Enter");
  await page.waitForTimeout(5000);

  // Alice dialog row: REAL mouse down/up at the row element center.
  // (JS .click() does not reach the row handler; no hardcoded coords.)
  const alice = page.getByText("Alice").first();
  await alice.waitFor({ timeout: 20000 });
  const box = await alice.boundingBox();
  if(!box) {
    throw new Error("Alice dialog row has no boundingBox");
  }
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
  await page.mouse.down();
  await page.waitForTimeout(120);
  await page.mouse.up();
  await page.waitForTimeout(4000);

  out.steps.chatOpened = !(await bodyText(page)).includes("Select a chat");
  out.steps.composer = await page.evaluate(() => {
    const els = [...document.querySelectorAll("[contenteditable=true], textarea")].filter((e) => !!e.offsetParent);
    if(els.length) {
      const el = els[els.length - 1];
      el.focus();
      return el.className.slice(0, 80);
    }
    return "not-found";
  });
  await page.screenshot({ path: path.join(EVIDENCE, "12-webk-chat-open.png") });

  const message = "hello from connector smoke " + Date.now();
  await page.keyboard.type(message);
  await page.waitForTimeout(800);
  await page.keyboard.press("Enter");
  await page.waitForTimeout(5000);
  const t2 = await bodyText(page);
  out.steps.sendVisible = t2.includes(message);
  out.steps.afterSend = t2;
  await page.screenshot({ path: path.join(EVIDENCE, "13-webk-after-send.png") });
  out.logs = logs.slice(-8);

  if(!out.steps.chatOpened || out.steps.composer === "not-found" || !out.steps.sendVisible) {
    failed = true;
  }
} catch(e) {
  out.error = String(e).slice(0, 600);
  failed = true;
} finally {
  try {
    await browser?.close();
  } catch {}
  srv.kill();
}
console.log(JSON.stringify(out, null, 1).slice(0, 4500));
if(failed) {
  process.exit(1);
}
