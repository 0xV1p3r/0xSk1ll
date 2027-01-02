#!/usr/bin/env node
// Screenshots of the GUI against the dev mock Daemon (`?mock=<scenario>`, crates/sk1ll-gui/ui/src/dev/mock.ts)
// in light and dark mode, with headless Chrome. Starts Vite on a free port, so parallel worktrees don't collide.
// Usage: node scripts/shots.mjs [--out DIR] [--width PX] [scenario or state ...]
import { spawn } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import { createServer } from "node:net";
import { resolve } from "node:path";

const args = process.argv.slice(2);
let out = resolve("target/shots");
const outIdx = args.indexOf("--out");
if (outIdx >= 0) { out = resolve(args[outIdx + 1]); args.splice(outIdx, 2); }
let width = 1440;
const widthIdx = args.indexOf("--width");
if (widthIdx >= 0) { width = Number(args[widthIdx + 1]); args.splice(widthIdx, 2); }
// States a scenario only reaches after some input. Each step focuses an element and types into it, picks its option, or clicks it.
const states = {
  "library-sk1ll": { scenario: "default", steps: [
    { at: "#main button", text: "New", click: true }, { at: "[role=menuitem]", text: "Add sk1ll skill", click: true }] },
  "library-search": { scenario: "repo-findings", steps: [
    { at: "#skill-search", type: "pull request" }, { at: "#skill-harness", pick: "claude" }] },
  "library-item": { scenario: "default", steps: [
    { at: 'tr[aria-label^="View Personal code-review"]', click: true }, { at: "[role=dialog] summary", text: "Where it", click: true },
    { at: "[role=dialog] button", text: "Add tag", click: true }, { at: "#new-tag", type: "w" }] },
  "library-marks": { scenario: "marks", steps: [{ at: "#main th button", text: "Changed", click: true }] },
  "library-filters": { scenario: "marks", steps: [
    { at: "#main button", text: "Filters", click: true }, { at: "[role=menuitemcheckbox]", text: "Favorites", click: true }] },
  "library-saved": { scenario: "marks", steps: [{ at: "#main button", text: "Saved searches", click: true }] },
  "library-save-search": { scenario: "marks", steps: [
    { at: "#skill-type", pick: "personal" }, { at: "#main button", text: "Saved searches", click: true },
    { at: "[role=menuitem]", text: "Save this search", click: true }, { at: "#search-name", type: "broken skills" }] },
  "library-selected": { scenario: "marks", steps: [
    { at: '[role=checkbox][aria-label="Select all items shown"]', click: true }, { at: "#skill-type", pick: "personal" }] },
  "library-bulk-tags": { scenario: "marks", steps: [
    { at: '[role=checkbox][aria-label="Select code-review"]', click: true }, { at: '[role=checkbox][aria-label="Select deploy"]', click: true },
    { at: "#main button", text: "Edit tags", click: true }, { at: 'button[aria-label^="Remove tag ops"]', click: true }, { at: "#new-tag", type: "w" }] },
  "library-bulk-collection": { scenario: "marks", steps: [
    { at: '[role=checkbox][aria-label="Select code-review"]', click: true }, { at: '[role=checkbox][aria-label="Select deploy"]', click: true },
    { at: "#main button", text: "Collection…", click: true }] },
  "library-pinned-item": { scenario: "marks", steps: [{ at: 'tr[aria-label^="View Personal deploy"]', click: true }] },
  "library-line": { scenario: "default", steps: [
    { at: 'tr[aria-label^="View Personal code-review"]', click: true }, { at: "[role=dialog] button", text: "SKILL.md:12", click: true }] },
  "assignment": { scenario: "default", steps: [{ at: "nav button", text: "Assignment", click: true }] },
  "collections": { scenario: "collections", steps: [{ at: "nav button", text: "Collections", click: true }] },
  "collections-empty": { scenario: "default", steps: [{ at: "nav button", text: "Collections", click: true }] },
  "collections-unreadable": { scenario: "collections-unreadable", steps: [{ at: "nav button", text: "Collections", click: true }] },
  "collections-new": { scenario: "collections", steps: [
    { at: "nav button", text: "Collections", click: true }, { at: "#main button", text: "New collection", click: true }] },
  "collections-detail": { scenario: "collections", steps: [
    { at: "nav button", text: "Collections", click: true }, { at: 'tr[aria-label^="View collection Release work"]', click: true }] },
  "collections-turn-off": { scenario: "collections", steps: [
    { at: "nav button", text: "Collections", click: true }, { at: 'tr[aria-label^="View collection Release work"]', click: true },
    { at: 'li[aria-label="workstation / claude"] button', text: "Off", click: true }] },
  "collections-members": { scenario: "collections", steps: [
    { at: "nav button", text: "Collections", click: true }, { at: 'tr[aria-label^="View collection Release work"]', click: true },
    { at: "[role=dialog] button", text: "Add members", click: true }] },
  "collections-delete": { scenario: "collections", steps: [
    { at: "nav button", text: "Collections", click: true }, { at: 'tr[aria-label^="View collection Release work"]', click: true },
    { at: "[role=dialog] button", text: "Delete…", click: true }] },
  "collections-assignment": { scenario: "collections", steps: [{ at: "nav button", text: "Assignment", click: true }] },
  "collections-history": { scenario: "collections", steps: [
    { at: "nav button", text: "Assignment", click: true }, { at: "#main button", text: "History", click: true },
    { at: 'button[aria-label="Details of revision 42"]', click: true }] },
  "machines": { scenario: "request", steps: [{ at: "nav button", text: "Machines", click: true }] },
  "machines-problems": { scenario: "unlinked", steps: [
    { at: "nav button", text: "Machines", click: true }, { at: 'button[aria-label="Check the connection to homelab at dev@homelab"]', click: true }] },
  "machines-mismatch": { scenario: "unlinked", steps: [
    { at: "nav button", text: "Machines", click: true }, { at: 'button[aria-label="Check the connection to homelab at dev@homelab.lan"]', click: true }] },
  "machines-destinations": { scenario: "default", steps: [
    { at: "nav button", text: "Machines", click: true }, { at: 'button[aria-label="Details of laptop"]', click: true }] },
  "machines-direct": { scenario: "unlinked", steps: [
    { at: "nav button", text: "Machines", click: true }, { at: 'button[aria-label="Details of laptop"]', click: true },
    { at: 'button[aria-label="Details of tablet"]', click: true }] },
  "machines-over": { scenario: "unlinked", steps: [
    { at: "nav button", text: "Machines", click: true }, { at: 'button[aria-label="Details of tablet"]', click: true }] },
  "connect": { scenario: "alone", steps: [
    { at: "nav button", text: "Machines", click: true }, { at: "#main button", text: "Connect a Machine", click: true },
    { at: "#peer-destination", type: "me@desktop" }, { at: "[role=dialog] button", text: "Find Machine", click: true }] },
  "connect-trust": { scenario: "alone", steps: [
    { at: "nav button", text: "Machines", click: true }, { at: "#main button", text: "Connect a Machine", click: true },
    { at: 'button[aria-label="Use nas"]', click: true }, { at: "[role=dialog] button", text: "Find Machine", click: true }] },
  "connect-key": { scenario: "alone", steps: [
    { at: "nav button", text: "Machines", click: true }, { at: "#main button", text: "Connect a Machine", click: true },
    { at: 'button[aria-label="Use attic"]', click: true }, { at: "[role=dialog] button", text: "Find Machine", click: true },
    { at: "[role=dialog] button", text: "Set up a dedicated key", click: true }, { at: "[role=dialog] button", text: "Add it by hand" }] },
  "resolve": { scenario: "diverged", steps: [{ at: "#main button", text: "Review and merge", click: true }] },
  "backup-modes": { scenario: "backup-auth", steps: [
    { at: "nav button", text: "Settings", click: true }, { at: '#main button', text: 'Change remote' }] },
  "settings": { scenario: "default", steps: [{ at: "nav button", text: "Settings", click: true }] },
  "draft": { scenario: "default", steps: [{ at: "nav button", text: "Draft", click: true }] },
  "library-history": { scenario: "default", steps: [
    { at: 'tr[aria-label^="View Personal code-review"]', click: true }, { at: "[role=dialog] button", text: "History", click: true },
    { at: "[role=dialog] ol button", text: "Say what it reviews", click: true }] },
  "library-deleted": { scenario: "default", steps: [
    { at: "#main button", text: "Deleted items", click: true }, { at: "[role=dialog] ul button", text: "changelog", click: true },
    { at: "[role=dialog] button", text: "Restore into Draft", click: true }] },
  "activity": { scenario: "default", steps: [{ at: "nav button", text: "Activity", click: true }] },
  "activity-filtered": { scenario: "default", steps: [
    { at: "nav button", text: "Activity", click: true }, { at: "#activity-action", pick: "backup_failed" }] },
  "assignment-history": { scenario: "default", steps: [
    { at: "nav button", text: "Assignment", click: true }, { at: "#main button", text: "History", click: true },
    { at: 'button[aria-label="Details of revision 41"]', click: true }] },
  "assignment-undo": { scenario: "default", steps: [
    { at: "nav button", text: "Assignment", click: true }, { at: "#main button", text: "History", click: true },
    { at: 'button[aria-label="Undo revision 41"]', click: true }] },
  "assignment-snapshots": { scenario: "default", steps: [
    { at: "nav button", text: "Assignment", click: true }, { at: "#main button", text: "History", click: true },
    { at: "[role=dialog] button", text: "Snapshots", click: true }, { at: 'button[aria-label^="Compare Before"]', click: true }] },
  "settings-restore": { scenario: "default", steps: [
    { at: "nav button", text: "Settings", click: true }, { at: "#main button", text: "Restore configuration", click: true }] },
  "recovery": { scenario: "recovery", steps: [
    { at: "nav button", text: "Conflicts", click: true }, { at: "#main section button", text: "Changes you discarded", click: true },
    { at: '[role=checkbox][aria-label^="Select Changes you discarded"]', click: true }] },
  "recovery-restore": { scenario: "recovery", steps: [
    { at: "nav button", text: "Conflicts", click: true }, { at: '[role=checkbox][aria-label^="Select Replaced with"]', click: true },
    { at: '[role=checkbox][aria-label="Select code-review from claude"]', click: true }, { at: "#main button", text: "Bring back…", click: true }] },
  "recovery-delete": { scenario: "recovery", steps: [
    { at: "nav button", text: "Conflicts", click: true }, { at: '[role=checkbox][aria-label^="Select Changes you discarded"]', click: true },
    { at: "#main button", text: "Delete…", click: true }] },
  "recovery-export": { scenario: "recovery", steps: [
    { at: "nav button", text: "Conflicts", click: true }, { at: '[role=checkbox][aria-label^="Select Changes you discarded"]', click: true },
    { at: "#main button", text: "Export…", click: true }] },
  "relations": { scenario: "relations", steps: [
    { at: 'tr[aria-label^="View Personal deploy"]', click: true }, { at: "[role=dialog] button", text: "Relations", click: true }] },
  "relations-below": { scenario: "relations", steps: [
    { at: 'tr[aria-label^="View Personal code-review"]', click: true }, { at: "[role=dialog] button", text: "Relations", click: true },
    { at: 'section[aria-label="If you delete it"]' }] },
  "relations-add": { scenario: "relations", steps: [
    { at: 'tr[aria-label^="View Import pdf"]', click: true }, { at: "[role=dialog] button", text: "Relations", click: true },
    { at: "[role=dialog] button", text: "Add relation", click: true }, { at: "#relation-search", type: "re" }] },
  "relations-turn-off": { scenario: "relations", steps: [
    { at: "nav button", text: "Assignment", click: true }, { at: '[role=checkbox][aria-label^="skill:code-review in workstation / codex"]', click: true }] },
  "relations-delete": { scenario: "relations", steps: [
    { at: 'tr[aria-label^="View Personal code-review"]', click: true }, { at: "[role=dialog] button", text: "Delete…", click: true }] },
  "import-related": { scenario: "relations", steps: [
    { at: "nav button", text: "Imports", click: true }, { at: "#main button", text: "Add Import", click: true },
    { at: "#import-link", type: "https://github.com/example/skills/tree/main/skills/pdf" }, { at: "[role=dialog] button", text: "Find Skills", click: true },
    { at: '[role=checkbox][aria-label="Also add forms"]', click: true }, { at: '[role=checkbox][aria-label="Require forms in pdf"]', click: true }] },
  "clone": { scenario: "first-run", steps: [
    { at: "input[value=clone]", click: true }, { at: "button", text: "Continue", click: true }] },
};
const scenarios = args.length ? args : [
  "default", "empty", "alone", "backup", "backup-auth", "first-run", "review", "request", "diverged", "unreachable", ...Object.keys(states),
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

// Drives Chrome over CDP: `--screenshot --window-size` counts the browser toolbar in the window height,
// so the page is laid out shorter than the image and leaves a blank band at the bottom.
async function shoot(url, pref, file, steps = []) {
  const proc = spawn(chrome, [
    "--headless=new", "--disable-gpu", "--hide-scrollbars", "--no-first-run",
    `--user-data-dir=${resolve(out, ".chrome-profile")}`,
    `--blink-settings=preferredColorScheme=${pref}`,
    "--remote-debugging-port=0", "about:blank",
  ], { stdio: ["ignore", "ignore", "pipe"] });
  const exited = new Promise((res) => proc.once("close", res));
  let ws, timer;
  try {
    await Promise.race([
      new Promise((_, rej) => { timer = setTimeout(() => rej(new Error("timed out")), 60000); }),
      (async () => {
        const endpoint = await new Promise((res, rej) => {
          let log = "";
          proc.once("error", rej);
          proc.once("close", (code) => rej(new Error(`Chrome exited (${code}): ${log}`)));
          proc.stderr.on("data", (d) => { log += d; const m = log.match(/DevTools listening on (ws:\S+)\s/); if (m) res(m[1]); });
        });
        const targets = await (await fetch(`http://${new URL(endpoint).host}/json/list`)).json();
        ws = new WebSocket(targets.find((t) => t.type === "page").webSocketDebuggerUrl);
        await new Promise((res, rej) => { ws.onopen = res; ws.onerror = () => rej(new Error("CDP connection failed")); });
        const pending = new Map();
        let id = 0, settled;
        ws.onmessage = ({ data }) => {
          const msg = JSON.parse(data);
          if (msg.method === "Emulation.virtualTimeBudgetExpired") settled();
          const call = pending.get(msg.id);
          if (!call) return;
          pending.delete(msg.id);
          if (msg.error) call.rej(new Error(msg.error.message)); else call.res(msg.result);
        };
        const send = (method, params = {}) => new Promise((res, rej) => {
          pending.set(++id, { res, rej });
          ws.send(JSON.stringify({ id, method, params }));
        });
        await send("Emulation.setDeviceMetricsOverride", { width, height: 900, deviceScaleFactor: 1, mobile: false });
        const { errorText } = await send("Page.navigate", { url });
        if (errorText) throw new Error(errorText);
        const idle = async () => {
          const expired = new Promise((res) => { settled = res; });
          await send("Emulation.setVirtualTimePolicy", { policy: "pauseIfNetworkFetchesPending", budget: 4000 });
          await expired;
        };
        await idle();
        for (const step of steps) {
          const { exceptionDetails } = await send("Runtime.evaluate", { expression: `(${(({ at, text, click, pick }) => {
            const target = [...document.querySelectorAll(at)].find((el) => !text || el.textContent.includes(text));
            if (!target) throw new Error(`nothing matches ${at} ${text ?? ""}`);
            target.scrollIntoView({ block: "nearest" }); if (click) target.click(); else target.focus();
            if (pick !== undefined) { target.value = pick; target.dispatchEvent(new Event("change", { bubbles: true })); }
          }).toString()})(${JSON.stringify(step)})` });
          if (exceptionDetails) throw new Error(exceptionDetails.exception?.description ?? exceptionDetails.text);
          if (step.type) await send("Input.insertText", { text: step.type });
          await idle();
        }
        // With virtual time paused, the first capture can be of the frame before the last step's; it brings on the next one.
        await send("Page.captureScreenshot", { format: "png" });
        const { data } = await send("Page.captureScreenshot", { format: "png" });
        writeFileSync(file, Buffer.from(data, "base64"));
      })(),
    ]);
  } finally {
    clearTimeout(timer);
    ws?.close();
    proc.kill();
    await exited; // the next shot reuses the profile
  }
}

let failed = 0;
for (const scenario of scenarios) {
  for (const [theme, pref] of [["light", 1], ["dark", 0]]) {
    const file = resolve(out, `${scenario}-${theme}.png`);
    try {
      const state = states[scenario];
      await shoot(`${base}?mock=${encodeURIComponent(state?.scenario ?? scenario)}`, pref, file, state?.steps);
      console.log(`shot  ${file}`);
    } catch (e) {
      console.error(`FAIL  ${scenario} ${theme}: ${e.message}`); failed++;
    }
  }
}
stop();
process.exit(failed ? 1 : 0);
