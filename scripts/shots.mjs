#!/usr/bin/env node
// Screenshots of the GUI against the dev mock Daemon (`?mock=<scenario>`, crates/sk1ll-gui/ui/src/dev/mock.ts)
// in light and dark mode, with headless Chrome. Starts Vite on a free port, so parallel worktrees don't collide.
// Usage: node scripts/shots.mjs [--out DIR] [scenario ...]
import { spawn, execFileSync } from "node:child_process";
import { mkdirSync } from "node:fs";
import { createServer } from "node:net";
import { resolve } from "node:path";

const args = process.argv.slice(2);
let out = resolve("target/shots");
const outIdx = args.indexOf("--out");
if (outIdx >= 0) { out = resolve(args[outIdx + 1]); args.splice(outIdx, 2); }
const scenarios = args.length ? args : [
  "default", "empty", "self", "awaiting", "auth", "revoked", "unreachable",
  "standalone", "standalone-first-run", "standalone-origin",
];
const chrome = process.env.CHROME_PATH ?? "google-chrome";
mkdirSync(out, { recursive: true });

const port = await new Promise((res) => {
  const srv = createServer().listen(0, "127.0.0.1", () => { const { port } = srv.address(); srv.close(() => res(port)); });
});
const ui = resolve("crates/sk1ll-gui/ui");
const vite = spawn(resolve(ui, "node_modules/.bin/vite"), ["--host", "127.0.0.1", "--port", String(port), "--strictPort"], {
  cwd: ui, stdio: ["ignore", "pipe", "inherit"], detached: true,
});
const stop = () => { try { process.kill(-vite.pid, "SIGTERM"); } catch {} };
process.on("exit", stop);
process.on("SIGINT", () => process.exit(130));

const base = `http://127.0.0.1:${port}/`;
for (let i = 0; ; i++) {
  try { if ((await fetch(base)).ok) break; } catch {}
  if (i > 150) { console.error("vite did not start"); process.exit(1); }
  await new Promise((r) => setTimeout(r, 200));
}

let failed = 0;
for (const scenario of scenarios) {
  for (const [theme, pref] of [["light", 1], ["dark", 0]]) {
    const file = resolve(out, `${scenario}-${theme}.png`);
    try {
      execFileSync(chrome, [
        "--headless=new", "--disable-gpu", "--hide-scrollbars", "--no-first-run",
        `--user-data-dir=${resolve(out, ".chrome-profile")}`,
        `--blink-settings=preferredColorScheme=${pref}`,
        "--window-size=1440,900", "--virtual-time-budget=4000",
        `--screenshot=${file}`, `${base}?mock=${encodeURIComponent(scenario)}`,
      ], { stdio: "ignore", timeout: 60000 });
      console.log(`shot  ${file}`);
    } catch (e) {
      console.error(`FAIL  ${scenario} ${theme}: ${e.message}`); failed++;
    }
  }
}
stop();
process.exit(failed ? 1 : 0);
