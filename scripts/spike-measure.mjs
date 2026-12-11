// Spike S1 measurement harness - browser mode (Vite preview + Chrome).
// Proves G4 scroll mechanics + G5 input + G6 media UI in BROWSER mode only.
// Does NOT prove WebKitGTK parity (G7), real TDLib login/sync (G2/G3), or G8.
import { chromium } from "playwright-core";
import { spawn } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
const OUT = "spike-evidence";
mkdirSync(OUT, { recursive: true });
const result = { startedAt: new Date().toISOString(), gates: {}, errors: [] };
const preview = spawn("bunx", ["vite", "preview", "--port", "4173", "--strictPort"], { stdio: "ignore" });
async function waitUp() { for (let i = 0; i < 60; i++) { try { const r = await fetch("http://127.0.0.1:4173/"); if (r.ok) return; } catch {} await new Promise((s) => setTimeout(s, 500)); } throw new Error("preview never up"); }
let browser;
try {
  await waitUp();
  browser = await chromium.launch({ executablePath: "/usr/bin/google-chrome", args: ["--no-sandbox"] });
  const page = await browser.newPage({ viewport: { width: 1400, height: 900 } });
  page.setDefaultTimeout(15000);
  const log = (k, v) => { result.gates[k] = v; console.log(k, JSON.stringify(v)); };
  await page.goto("http://127.0.0.1:4173/", { waitUntil: "networkidle" });
  await page.getByTestId("auth-api-id").fill("1234567");
  await page.getByTestId("auth-api-hash").fill("0123456789abcdef0123456789abcdef");
  await page.locator("button[type=submit]").first().click();
  await page.getByTestId("auth-phone").fill("+1 555 000 1234");
  await page.locator("button[type=submit]").first().click();
  await page.getByTestId("auth-code").fill("00000");
  await page.locator("button[type=submit]").first().click();
  await page.waitForTimeout(600);
  const wrongCodeRejected = await page.getByTestId("auth-code").isVisible().catch(() => false);
  await page.getByTestId("auth-code").fill("12345");
  await page.locator("button[type=submit]").first().click();
  await page.getByTestId("auth-password").fill("spike-password");
  await page.locator("button[type=submit]").first().click();
  await page.getByTestId("dialog-row").first().waitFor();
  log("auth_mock_flow", { reachedDialogList: true, wrongCodeRejectedStaysOnCodeStep: wrongCodeRejected });
  await page.screenshot({ path: OUT + "/01-dialogs-light.png" });
  await page.getByTestId("dialog-row").filter({ hasText: "10,000" }).first().click();
  await page.waitForTimeout(1500);
  log("g4_at_open", { mountedRows: await page.locator("[data-message-row]").count() });
  await page.evaluate(() => {
    window.__spike = { deltas: [], maxMounted: 0 };
    let last = performance.now();
    const tick = (t) => { window.__spike.deltas.push(t - last); last = t; const n = document.querySelectorAll("[data-message-row]").length; if (n > window.__spike.maxMounted) window.__spike.maxMounted = n; if (window.__spike.on !== false) requestAnimationFrame(tick); };
    requestAnimationFrame(tick);
  });
  const jumpBtn = page.getByRole("button", { name: /jump to oldest/i }).first();
  if (await jumpBtn.isVisible().catch(() => false)) await jumpBtn.click().catch(() => {});
  await page.mouse.move(700, 450);
  const t0 = Date.now(); let dir = -1;
  while (Date.now() - t0 < 20000) { await page.mouse.wheel(0, dir * 1400); if (Math.random() < 0.25) dir *= -1; await page.waitForTimeout(120); }
  const g4 = await page.evaluate(() => { const s = window.__spike; s.on = false; const ds = s.deltas.filter((d) => d > 0 && d < 5000); const fps = ds.length ? Math.round(1000 / (ds.reduce((a, b) => a + b, 0) / ds.length)) : 0; return { fpsAvgApprox: fps, frames: ds.length, maxFrameMs: ds.length ? Math.round(Math.max(...ds)) : 0, stallsOver100ms: ds.filter((d) => d > 100).length, maxMountedRows: s.maxMounted, mountedRowsNow: document.querySelectorAll("[data-message-row]").length }; });
  log("G4_scroll_browser_chrome", Object.assign({}, g4, { passRule: ">=50fps no stall>100ms mounted<=250", verdict: (g4.fpsAvgApprox >= 50 && g4.stallsOver100ms === 0 && g4.maxMountedRows <= 250) ? "PASS browser-mode only" : "CHECK numbers" }));
  await page.screenshot({ path: OUT + "/02-chat-10k-light.png" });
  const rowsBefore = await page.locator("[data-message-row]").count();
  await page.getByTestId("composer-input").click();
  await page.keyboard.type("spike measurement hello");
  await page.keyboard.press("Enter");
  await page.waitForTimeout(800);
  const sentVisible = await page.locator("[data-message-row]").filter({ hasText: "spike measurement hello" }).count();
  await page.getByRole("button", { name: "Emoji" }).click();
  await page.waitForTimeout(300);
  await page.getByRole("button", { name: /^Insert emoji/ }).first().click();
  await page.waitForTimeout(300);
  const composerAfterEmoji = await page.getByTestId("composer-input").inputValue();
  const pasteOk = await page.evaluate(() => { const ta = document.querySelector('[data-testid="composer-input"]'); const png = new Uint8Array([137,80,78,71,13,10,26,10]); const file = new File([png], "spike.png", { type: "image/png" }); const dt = new DataTransfer(); dt.items.add(file); const ev = new ClipboardEvent("paste", { clipboardData: dt, bubbles: true, cancelable: true }); ta.dispatchEvent(ev); return true; });
  await page.waitForTimeout(800);
  const rowsAfterPaste = await page.locator("[data-message-row]").count();
  log("G5_input_browser", { enterSendVisible: sentVisible > 0, emojiInserted: composerAfterEmoji.length > 0, pasteEventDispatched: pasteOk, rowsBefore: rowsBefore, rowsAfterPaste: rowsAfterPaste, imeComposition: "UNMEASURED needs Michael + installed IME" });
  const mediaClicked = await page.evaluate(() => { const rows = Array.from(document.querySelectorAll("[data-message-row]")); const target = rows.find((r) => r.querySelector("[data-media-launch]")); const el = target ? target.querySelector("[data-media-launch]") : null; if (el) { el.click(); return true; } return false; });
  await page.waitForTimeout(900);
  const viewerOpen = await page.locator('[role="dialog"]').first().isVisible().catch(() => false);
  log("G6_media_ui_browser", { mediaBubbleClicked: mediaClicked, viewerOpened: viewerOpen, realCodecs: "UNMEASURED no real media in mock; Q5 needs fixtures" });
  await page.screenshot({ path: OUT + "/03-media-viewer.png" });
  await page.keyboard.press("Escape");
  const settingsBtn = page.getByRole("button", { name: /settings/i }).first();
  if (await settingsBtn.isVisible().catch(() => false)) { await settingsBtn.click(); await page.waitForTimeout(600); await page.locator("text=Dark").first().click().catch(() => {}); await page.waitForTimeout(600); await page.keyboard.press("Escape"); await page.screenshot({ path: OUT + "/04-chat-dark.png" }); }
  log("screenshots", ["01-dialogs-light.png","02-chat-10k-light.png","03-media-viewer.png","04-chat-dark.png"]);
} catch (e) { result.errors.push(String(e).slice(0, 500)); console.error("MEASURE ERROR", e); }
finally { try { await browser?.close(); } catch {} preview.kill(); result.finishedAt = new Date().toISOString(); writeFileSync(OUT + "/measure.json", JSON.stringify(result, null, 2)); console.log("WROTE measure.json"); }
