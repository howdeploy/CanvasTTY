// Built Electron renderer + real account limits adapter, with synthetic native CLI accounts.
// All credentials, settings and app state are temporary; no real provider requests are made.
import assert from "node:assert/strict";
import { mkdtemp, mkdir, readFile, writeFile, chmod } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join, dirname } from "node:path";
import { createRequire } from "node:module";
import { fileURLToPath } from "node:url";
import { spawn } from "node:child_process";
const require = createRequire(import.meta.url);
const root = dirname(dirname(fileURLToPath(import.meta.url)));
const delay = ms => new Promise(resolve => setTimeout(resolve, ms));
if (!process.versions.electron) {
  const { SettingsStore } = await import("../src/main/services/SettingsStore.ts");
  const { LimitsService } = await import("../src/main/services/LimitsService.ts");
  const { createProviderCliRegistry } = await import("../src/main/services/providerCliRegistry.ts");
  const dir = await mkdtemp(join(tmpdir(), "canvastty-native-profiles-"));
  const binary = join(dir, "fixture-codex");
  await writeFile(binary, `#!${process.execPath}
import { createInterface } from 'node:readline';
const percent=process.env.CODEX_HOME.endsWith('alpha')?20:60;
createInterface({input:process.stdin}).on('line',line=>{
 const m=JSON.parse(line);if(m.id===undefined)return;
 const result=m.method==='account/read'?{requiresOpenaiAuth:true,account:{type:'chatgpt'}}:
 m.method==='account/rateLimits/read'?{rateLimits:{limitId:'codex',secondary:{usedPercent:percent,windowDurationMins:10080,resetsAt:Math.floor(Date.now()/1000)+86400}}}:{};
 process.stdout.write(JSON.stringify({id:m.id,result})+'\\n');
});
`);
  await chmod(binary, 0o755);
  const profiles = [];
  for (const id of ["alpha", "beta"]) {
    const home = join(dir, id); await mkdir(home);
    await writeFile(join(home, "auth.json"), JSON.stringify({ tokens: { account_id: `fixture-${id}`, access_token: "fixture" } }));
    profiles.push({ id, name: `Codex ${id}`, provider: "codex", homePath: home, binaryPath: binary, launcherEnabled: true, limitsEnabled: true });
  }
  const store = new SettingsStore(join(dir, "settings"), "en", "linux");
  await store.load();
  const settings = await store.update({ agentAccountProfiles: profiles, locale: "en", homeLauncherProviders: ["codex"],
    homeLimitProviders: ["codex"], terminalEngine: "xterm", defaultLaunchProfile: "normal", lastDirectory: dir });
  const limits = new LimitsService(createProviderCliRegistry(), "profile-smoke", { accountProfiles: () => profiles });
  let snapshot;
  try { snapshot = await limits.getProviders(["codex"]); } finally { limits.dispose(); }
  assert.deepEqual(snapshot.providers.map(p => [p.accountProfileId, p.state, p.windows?.[0]?.usedPercent]), [["alpha", "available", 20], ["beta", "available", 60]]);
  const switchedHome = join(dir, "alpha-switched"); await mkdir(switchedHome);
  await writeFile(join(switchedHome, "auth.json"), JSON.stringify({ tokens: { account_id: "fixture-switched", access_token: "fixture" } }));
  const switchedProfiles = profiles.map(p => p.id === "alpha" ? { ...p, homePath: switchedHome } : p);
  const switchedService = new LimitsService(createProviderCliRegistry(), "profile-smoke", { accountProfiles: () => switchedProfiles });
  let switchedSnapshot;
  try { switchedSnapshot = await switchedService.getProviders(["codex"]); } finally { switchedService.dispose(); }
  await writeFile(join(dir, "fixture.json"), JSON.stringify({ settings, snapshot, switchedHome, switchedSnapshot }));
  const env = { ...process.env }; delete env.ELECTRON_RUN_AS_NODE;
  const child = spawn(require("electron"), [fileURLToPath(import.meta.url), "--harness", dir], { env, stdio: "inherit" });
  const timer = setTimeout(() => child.kill("SIGKILL"), 60000);
  const code = await new Promise(resolve => child.once("exit", resolve)); clearTimeout(timer);
  console.log("Evidence directory:", dir);
  process.exitCode = code ?? 1;
} else {
  void (async () => {
    const { app, BrowserWindow, ipcMain, session } = require("electron");
    const dir = process.argv.at(-1);
    app.disableHardwareAcceleration();
    app.setPath("userData", join(dir, "userData"));
    app.setPath("sessionData", join(dir, "session"));
    const timer = setTimeout(() => app.exit(1), 50000);
    let win;
    try {
      console.log("profile smoke: waiting for Electron");
      await app.whenReady();
      console.log("profile smoke: Electron ready");
      const fixture = JSON.parse(await readFile(join(dir, "fixture.json"), "utf8"));
      let settings = fixture.settings, launched, holdLimits = false, releaseLimits;
      const preload = join(root, "out/preload/index.cjs");
      const channels = new Set([...((await readFile(preload, "utf8")).matchAll(/["']([a-z][\w-]*:[\w:-]+)["']/g))].map(m => m[1]));
      for (const channel of channels) ipcMain.handle(channel, async (_event, input) => {
        if (channel === "settings:get") return settings;
        if (channel === "settings:update") {
          if (input.agentAccountProfiles?.find(p => p.id === "alpha")?.homePath === fixture.switchedHome) holdLimits = true;
          settings = { ...settings, ...input };
          await writeFile(join(dir, "saved-settings.json"), JSON.stringify(settings));
          return settings;
        }
        if (channel === "limits:get") return holdLimits ? new Promise(resolve => { releaseLimits = resolve; }) : fixture.snapshot;
        if (channel === "agents:availability") return { codex: true, claude: true };
        if (channel === "window:get-state") return { isMacOS: false, maximized: false, fullscreen: false };
        if (channel === "update:status") return { type: "idle" };
        if (channel === "provider-secrets:status") return {};
        if (channel === "app:version") return "native-profile-smoke";
        if (channel === "materials:snapshot") return { revision: 0, materials: [], remarks: [], storage: { usedBytes: 0, limitBytes: 0 } };
        if (channel === "terminal:create") {
          launched = input;
          const accountProfile = settings.agentAccountProfiles.find(p => p.id === input.accountProfileId);
          return { ...input, id: "smoke-session", revision: 0, title: "Profile smoke", titleCustomized: false,
            role: "agent", status: "idle", startedAt: Date.now(), exitCode: null, failureDetails: null,
            accountProfile, size: { width: 700, height: 430 }, buffer: "", outputOffset: 0 };
        }
        if (channel === "terminal:read-buffer") return { buffer: "", outputOffset: 0 };
        if (channel === "plugins:card-decorations") return { badges: {}, actions: [] };
        if (channel === "plugins:launch-fields" || channel === "plugins:environment-kinds") return [];
        return /list|search|snapshot|sessions/i.test(channel) ? [] : null;
      });
      session.defaultSession.webRequest.onBeforeRequest((details, callback) => callback({ cancel: !/^(file|data|blob|canvastty-[a-z]+):/.test(details.url) }));
      win = new BrowserWindow({ show: false, paintWhenInitiallyHidden: true, width: 1440, height: 1000, webPreferences: { preload, contextIsolation: true, sandbox: false, nodeIntegration: false, offscreen: true, backgroundThrottling: false } });
      win.webContents.on("console-message", (details) => { if (details.level === "error") console.error("renderer:", details.message); });
      const js = code => win.webContents.executeJavaScript(code, true);
      const wait = async (code, label) => {
        const deadline = Date.now() + 12000;
        while (Date.now() < deadline) { if (await js(code).catch(() => false)) return; await delay(50); }
        throw new Error(`Timed out: ${label}; ${await js('document.body.innerText.slice(0,2000)')}`);
      };
      const capture = async name => {
        // DOM assertions can precede the offscreen compositor's next frame.
        await js("new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)))");
        await delay(200);
        await writeFile(join(dir, `${name}.png`), (await win.webContents.capturePage()).toPNG());
      };
      const press = async keyCode => {
        win.webContents.focus();
        win.webContents.sendInputEvent({ type: "keyDown", keyCode });
        if (keyCode === "Return") win.webContents.sendInputEvent({ type: "char", keyCode: "\r" });
        win.webContents.sendInputEvent({ type: "keyUp", keyCode });
        await delay(80);
      };
      console.log("profile smoke: loading built renderer");
      await win.loadFile(join(root, "out/renderer/index.html"));
      console.log("profile smoke: renderer loaded");
      await wait("document.querySelectorAll('.limit-row--available').length===2", "two native account quotas");
      const rows = await js("[...document.querySelectorAll('.limit-row')].map(e=>e.innerText)");
      assert.ok(rows[0].includes("Codex alpha") && rows[0].includes("20%"));
      assert.ok(rows[1].includes("Codex beta") && rows[1].includes("60%"));
      console.log("profile smoke: two account usage rows verified");
      await capture("home-usage");
      console.log("profile smoke: home captured");
      await js("document.querySelector('.settings-button').click();true");
      await wait("Boolean(document.querySelector('#settings-tab-agents'))", "settings panel");
      await js("document.querySelector('#settings-tab-agents').click();true");
      await wait("[...document.querySelectorAll('button')].some(b=>b.textContent.includes('Launchers & limits'))", "agents tabs");
      await js("[...document.querySelectorAll('button')].find(b=>b.textContent.includes('Launchers & limits')).click();true");
      await wait("Boolean(document.querySelector('.account-profiles'))", "account profile settings");
      await js("document.querySelector('.account-profiles').scrollIntoView({block:'start'});true");
      await capture("profiles-settings");
      await js("[...document.querySelectorAll('.account-profiles button')].find(b=>b.textContent.includes('Add profile')).click();true");
      await wait("Boolean(document.querySelector('.account-profiles__editor'))", "add profile form");
      await delay(200);
      await capture("profile-editor");
      await js(`(() => {const inputs=[...document.querySelectorAll('.account-profiles__editor input:not([type=checkbox])')];const set=Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value').set;set.call(inputs[0],'Third account');inputs[0].dispatchEvent(new Event('input',{bubbles:true}));set.call(inputs[1],${JSON.stringify(join(dir, 'third'))});inputs[1].dispatchEvent(new Event('input',{bubbles:true}));return true;})()`);
      await js("document.querySelectorAll('.account-profiles__editor input[type=checkbox]')[1].click();true");
      await js("document.querySelector('.account-profiles__editor').requestSubmit();true");
      await wait("document.querySelectorAll('.account-profiles__card').length===3 && !document.querySelector('.account-profiles__editor')", "third profile saved");
      assert.equal(settings.agentAccountProfiles.at(-1).name, "Third account");
      await js("document.querySelector('.account-profiles__card button').click();true");
      await wait("Boolean(document.querySelector('.account-profiles__editor'))", "edit same profile");
      await js(`(() => {const input=document.querySelectorAll('.account-profiles__editor input:not([type=checkbox])')[1];Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'value').set.call(input,${JSON.stringify(fixture.switchedHome)});input.dispatchEvent(new Event('input',{bubbles:true}));return true;})()`);
      await js("document.querySelector('.account-profiles__editor').requestSubmit();true");
      await wait("document.querySelectorAll('.limit-row--loading').length===2 && document.querySelectorAll('.limit-row--available').length===0", "old quota cleared after home switch");
      assert.equal(holdLimits, true);
      while (!releaseLimits) await delay(20);
      fixture.snapshot = fixture.switchedSnapshot; holdLimits = false; releaseLimits(fixture.snapshot);
      await wait("document.querySelectorAll('.limit-row--available').length===2 && [...document.querySelectorAll('.limit-row')][0].innerText.includes('60%')", "new account quota loaded");
      await js("document.querySelector('.settings-panel__close').click();true");
      await wait("!document.querySelector('.settings-panel--open')", "settings closed");
      await js("document.querySelector('.launcher-button[title=Codex]').click();true");
      await wait("Boolean(document.querySelector('.launch-account-profile__trigger'))", "account picker");
      assert.equal(await js("Boolean(document.querySelector('.launch-account-profile select'))"), false, "account picker uses app controls");
      await js("document.querySelector('.launch-account-profile__trigger').click();true");
      await wait("Boolean(document.querySelector('.launch-account-profile__menu:popover-open'))", "custom account menu");
      await wait("document.activeElement?.getAttribute('role')==='option'", "selected account receives focus");
      assert.deepEqual(await js("[...document.querySelectorAll('.launch-account-profile__option')].map(e=>e.dataset.accountId)"), ["", "alpha", "beta", settings.agentAccountProfiles.at(-1).id]);
      await capture("launch-account-menu");
      await press("End");
      assert.equal(await js("document.activeElement?.dataset.accountId"), settings.agentAccountProfiles.at(-1).id);
      await press("Home");
      assert.equal(await js("document.activeElement?.dataset.accountId"), "");
      await press("C");
      assert.equal(await js("document.activeElement?.dataset.accountId"), "alpha");
      await press("C");
      assert.equal(await js("document.activeElement?.dataset.accountId"), "beta", "repeating a letter cycles matching account names");
      await press("Home");
      for (const key of ["C", "O", "D", "E", "X", "Space", "B"]) await press(key);
      assert.equal(await js("document.activeElement?.dataset.accountId"), "beta", "typing an account-name prefix finds the matching option");
      await press("Escape");
      await wait("!document.querySelector('.launch-account-profile__menu:popover-open') && Boolean(document.querySelector('.launch-dialog'))", "Escape closes account menu only");
      assert.equal(await js("document.activeElement?.className"), "launch-account-profile__trigger");
      await press("C");
      await wait("Boolean(document.querySelector('.launch-account-profile__menu:popover-open')) && document.activeElement?.dataset.accountId==='alpha'", "typing on a closed account field opens and finds an account");
      await press("Escape");
      await press("Return");
      await wait("Boolean(document.querySelector('.launch-account-profile__menu:popover-open'))", "keyboard opens account menu");
      await press("Down"); await press("Down");
      assert.equal(await js("document.activeElement?.dataset.accountId"), "beta");
      await press("Return");
      await wait("!document.querySelector('.launch-account-profile__menu:popover-open') && document.querySelector('.launch-account-profile__trigger').textContent.includes('Codex beta')", "keyboard chooses account");
      await js("document.querySelector('.launch-account-profile__trigger').click();true");
      await wait("Boolean(document.querySelector('.launch-account-profile__menu:popover-open'))", "reopen account menu");
      const outside = await js("(()=>{const r=document.querySelector('.launch-dialog__provider').getBoundingClientRect();return {x:Math.round(r.x+r.width/2),y:Math.round(r.y+r.height/2)}})()");
      win.webContents.sendInputEvent({ type: "mouseDown", ...outside, button: "left", clickCount: 1 });
      win.webContents.sendInputEvent({ type: "mouseUp", ...outside, button: "left", clickCount: 1 });
      await wait("!document.querySelector('.launch-account-profile__menu:popover-open') && Boolean(document.querySelector('.launch-dialog'))", "outside click closes account menu only");
      await js("document.querySelector('.launch-account-profile__trigger').click();true");
      await wait("Boolean(document.querySelector('.launch-account-profile__menu:popover-open'))", "account menu before backdrop click");
      const backdrop = await js("(()=>{const r=document.querySelector('.dialog-backdrop').getBoundingClientRect();return {x:Math.round(r.x+4),y:Math.round(r.y+4)}})()");
      win.webContents.sendInputEvent({ type: "mouseDown", ...backdrop, button: "left", clickCount: 1 });
      win.webContents.sendInputEvent({ type: "mouseUp", ...backdrop, button: "left", clickCount: 1 });
      await wait("!document.querySelector('.launch-account-profile__menu:popover-open') && Boolean(document.querySelector('.launch-dialog'))", "backdrop dismisses menu before launcher");
      assert.ok(await js("document.querySelector('.launch-account-profile__trigger').textContent.includes('Codex beta')"), "backdrop dismissal preserves the account choice");
      const originalProfiles = settings.agentAccountProfiles;
      const originalHistory = settings.projectHistory;
      settings = { ...settings, projectHistory: Array.from({ length: 14 }, (_, i) => ({ path: `${dir}/recent-${i}`, lastLaunchedAt: i + 1, favorite: false })), agentAccountProfiles: [...originalProfiles, ...Array.from({ length: 20 }, (_, i) => ({
        ...originalProfiles[1], id: `overflow-${i}`, name: `Long account name ${i} — a separate subscription for a second workspace`,
        homePath: `/synthetic/accounts/with/a/long/directory/path/account-${i}`, limitsEnabled: false
      }))] };
      win.webContents.send("settings:changed", settings);
      await wait("document.querySelectorAll('.launch-account-profile__option').length===24", "many account options");
      await js("document.querySelector('.launch-projects__toggle').click();true");
      await wait("Boolean(document.querySelector('.launch-projects__list'))", "expanded recent projects");
      win.setContentSize(1000, 900); win.webContents.setZoomFactor(1.35);
      await delay(200);
      await js("document.querySelector('.launch-account-profile__trigger').click();true");
      await wait("Boolean(document.querySelector('.launch-account-profile__menu:popover-open'))", "small-window account menu");
      await press("End");
      const bounds = await js("(()=>{const m=document.querySelector('.launch-account-profile__menu'),r=m.getBoundingClientRect(),a=document.activeElement.getBoundingClientRect(),t=document.querySelector('.titlebar').getBoundingClientRect(),b=document.querySelector('.launch-account-profile__trigger').getBoundingClientRect();return {top:r.top,bottom:r.bottom,left:r.left,right:r.right,titlebarBottom:t.bottom,opensAbove:r.bottom<=b.top,height:innerHeight,width:innerWidth,scrolls:m.scrollHeight>m.clientHeight,visible:a.top>=r.top&&a.bottom<=r.bottom}})()");
      assert.ok(bounds.opensAbove, "expanded recent projects exercises upward popup placement");
      assert.ok(bounds.top >= bounds.titlebarBottom + 8 && bounds.bottom <= bounds.height - 8 && bounds.left >= 8 && bounds.right <= bounds.width - 8, JSON.stringify(bounds));
      assert.ok(bounds.scrolls && bounds.visible, "long account menu scrolls to the keyboard-focused item");
      await capture("launch-account-menu-small");
      await press("Escape");
      win.webContents.setZoomFactor(1); win.setContentSize(1440, 1000);
      settings = { ...settings, agentAccountProfiles: originalProfiles, projectHistory: originalHistory }; win.webContents.send("settings:changed", settings);
      await delay(200);
      await js("document.querySelector('.launch-account-profile__trigger').click();true");
      await wait("Boolean(document.querySelector('.launch-account-profile__menu:popover-open'))", "restored account menu");
      await press("Tab");
      await wait("!document.querySelector('.launch-account-profile__menu:popover-open')", "Tab leaves account menu");
      assert.equal(await js("document.activeElement?.getAttribute('aria-pressed')"), "true", "Tab continues to role controls");
      await capture("launch-picker");
      await js("document.querySelector('.launch-submit').click();true");
      await wait("Boolean(document.querySelector('.terminal-card__account-profile'))", "launched account badge");
      assert.equal(launched.accountProfileId, "beta");
      assert.equal(await js("document.querySelector('.terminal-card__account-profile').textContent"), "Codex beta");
      console.log("PASS native A/B quotas, add/save, custom account menu, keyboard selection/typeahead/Escape/Tab, outside/backdrop dismissal, upward titlebar-safe popup, long-list scrolling, home-switch invalidation, request routing and terminal badge");
      win.destroy(); clearTimeout(timer); app.exit(0);
    } catch (error) {
      console.error("profile smoke failed:", error);
      if (win && !win.isDestroyed()) await writeFile(join(dir, "failure.png"), (await win.webContents.capturePage()).toPNG()).catch(() => {});
      console.error(error); clearTimeout(timer); app.exit(1);
    }
  })();
}
