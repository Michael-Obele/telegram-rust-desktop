// Strip Web K's inline browser-support gate from the BUILT dist/index.html.
// Why: the gate document.writes an unsupported-browser page when a feature test
// fails; inside Tauri's wry webview one test fails (MiniBrowser/Chrome pass),
// blanking the app. Our runtime is pinned WebKitGTK (proven capable), so the
// gate is advisory-only here. Dist-only postprocess: upstream source untouched,
// survives rebases. Also copy public/assets (copyPublicDir:false upstream).
import { readFileSync, writeFileSync, cpSync, existsSync } from 'node:fs';
const htmlPath = 'dist/index.html';
let html = readFileSync(htmlPath, 'utf8');
const before = html.length;
html = html.replace(/<script[^>]*>([\s\S]*?)<\/script>/g, (m, body) => body.includes('tweb-open-unsupported') ? '' : m);
writeFileSync(htmlPath, html);
console.log('gate stripped:', before !== html.length);
if (existsSync('public/assets')) cpSync('public/assets', 'dist/assets', { recursive: true });
console.log('assets copied');
