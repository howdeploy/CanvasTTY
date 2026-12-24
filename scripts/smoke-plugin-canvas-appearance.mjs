// Actual SDK -> sandbox iframe -> React card -> Chromium paint. Uses an isolated profile.
import assert from "node:assert/strict";
import { readFile, writeFile, mkdir, mkdtemp } from "node:fs/promises";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { createRequire } from "node:module";
import { spawn } from "node:child_process";
import vm from "node:vm";

const require = createRequire(import.meta.url);
const root = dirname(dirname(fileURLToPath(import.meta.url)));
if (!process.versions.electron) {
  const index = process.argv.indexOf("--output");
  const dir = index >= 0 ? resolve(process.argv[index + 1]) : await mkdtemp(join(tmpdir(), "canvas-appearance-"));
  await mkdir(dir, { recursive: true });
  const source = await readFile(join(root, "src/main/services/PluginManager.ts"), "utf8");
  const marker = "const PLUGIN_SDK_SOURCE = ";
  const literal = source.slice(source.indexOf(marker) + marker.length, source.indexOf("const PLUGIN_INPUT_BRIDGE_SOURCE = ")).trim().replace(/;\s*$/, "");
  await writeFile(join(dir, "sdk.js"), vm.runInNewContext(literal));
  const { build } = await import("esbuild");
  await build({
    stdin: {
      resolveDir: root, loader: "jsx", contents: `
        import React from "react";
        import {createRoot} from "react-dom/client";
        import {PluginCanvasCard} from "./src/renderer/src/features/plugins/PluginCanvasCard.tsx";
        import {PluginFrame} from "./src/renderer/src/features/plugins/PluginFrame.tsx";
        import {createCameraStore} from "./src/renderer/src/features/workspace/cameraStore.ts";
        window.canvasTTY={window:{platform:"win32"},plugins:{onStorageChanged:()=>()=>{}}};
        window.errors=[];
        const noop=()=>{};
        const contribution={id:"panel",kind:"canvas-app",title:"Background demo",entry:"index.html",defaultSize:{width:440,height:320},minSize:{width:280,height:200}};
        const plugin={manifest:{id:"com.example.canvas-appearance",name:"Canvas background demo",version:"1.0.0",permissions:[],contributions:[contribution]},sourceUrl:"https://example.com/demo",enabled:true,installedAt:1,selectedModules:[]};
        const camera=createCameraStore({x:0,y:0,zoom:1});
        const props={plugin,contribution,camera,locale:"en",palette:"night",stackIndex:1,snapEnabled:false,sessions:[],limits:null,getSnapTargets:()=>[],onActivate:noop,onBoundsChange:noop,onDispose:noop,onOpenLauncher:noop,onError:message=>window.errors.push(message),captureCanvasWheelOverWidgets:false,onWidgetFocus:noop,onWidgetHoverChange:noop,onCanvasWheel:noop};
        let generation=0;
        const renderer=createRoot(document.getElementById("root"));
        window.remount=()=>{generation++;render();};
        window.setZoom=zoom=>camera.set({x:0,y:0,zoom});
        function render(){renderer.render(<>
          <PluginCanvasCard key={"first"+generation} {...props} instance={{id:"first",title:"First window",position:{x:20,y:30},size:{width:440,height:320}}}/>
          <PluginCanvasCard key="second" {...props} instance={{id:"second",title:"Second window",position:{x:500,y:30},size:{width:440,height:320}}}/>
          <div style={{position:"absolute",left:20,top:400,width:400,height:120}}><PluginFrame {...props} contribution={{...contribution,kind:"home-widget"}} onFocus={noop} onHoverChange={noop} onCanvasWheel={noop}/></div>
        </>);}
        let sequence=0;
        window.ask=(index,method,params)=>new Promise((resolve,reject)=>{
          const target=document.querySelectorAll("iframe")[index].contentWindow;
          const id=++sequence;
          const timeout=setTimeout(()=>{window.removeEventListener("message",receive);reject(Error("Fixture reply timeout"));},5000);
          function receive(event){if(event.source!==target||event.data?.testReply!==id)return;clearTimeout(timeout);window.removeEventListener("message",receive);resolve(event.data);}
          window.addEventListener("message",receive);
          target.postMessage({testCommand:id,method,params},"*");
        });
        render();
      `
    },
    outfile: join(dir, "renderer.js"), bundle: true, platform: "browser", format: "esm",
    jsx: "automatic", loader: { ".svg": "dataurl" }, logLevel: "silent"
  });
  await writeFile(join(dir, "app.css"), await readFile(join(root, "src/renderer/src/styles/app.css")));
  await writeFile(join(dir, "index.html"), `<!doctype html><meta charset="utf-8"><link rel="stylesheet" href="app.css"><style>
    :root{color-scheme:dark;--surface:#203040;--surface-soft:#405060;--ui-scale:1}
    body{margin:0;background:repeating-linear-gradient(45deg,#c08040 0 30px,#406090 30px 60px);min-height:100vh}
    </style><div id="root"></div><script type="module" src="renderer.js"></script>`);
  const env = { ...process.env };
  delete env.ELECTRON_RUN_AS_NODE;
  const child = spawn(require("electron"), [fileURLToPath(import.meta.url), "--harness", dir], { env, windowsHide: true, stdio: "inherit" });
  process.exitCode = await new Promise((resolve, reject) => { child.once("exit", code => resolve(code ?? 1)); child.once("error", reject); });
} else {
  // Electron waits for its ESM entry to finish before emitting ready.
  void (async () => {
  const { app, BrowserWindow, protocol } = require("electron");
  const dir = process.argv.at(-1);
  app.setPath("userData", join(dir, "profile"));
  app.setPath("sessionData", join(dir, "session"));
  app.disableHardwareAcceleration();
  protocol.registerSchemesAsPrivileged([{ scheme: "canvastty-plugin", privileges: { standard: true, secure: true, supportFetchAPI: true } }]);
  const deadline = setTimeout(() => { console.error("FAIL canvas appearance smoke timed out"); app.exit(1); }, 45000);
  try {
    await app.whenReady();
    const sdk = await readFile(join(dir, "sdk.js"), "utf8");
    protocol.handle("canvastty-plugin", request => {
      const url = new URL(request.url);
      if (url.hostname === "host" && url.pathname === "/sdk.js") return new Response(sdk, { headers: { "content-type": "application/javascript" } });
      if (url.pathname === "/fixture.js") return new Response(`
        CanvasTTYPlugin.ready();
        addEventListener("message",async event=>{
          if(event.source!==parent||!event.data?.testCommand)return;
          const {testCommand,method,params}=event.data;
          try{const value=method==="canvas.setAppearance"?await CanvasTTYPlugin.canvas.setAppearance(params):await CanvasTTYPlugin.request(method,params);parent.postMessage({testReply:testCommand,ok:true,value},"*");}
          catch(error){parent.postMessage({testReply:testCommand,ok:false,error:error.message},"*");}
        });`, { headers: { "content-type": "application/javascript" } });
      return new Response(`<html style="color-scheme:dark"><head><script src="canvastty-plugin://host/sdk.js" defer></script><script src="fixture.js" defer></script></head><body style="background:transparent;color:white;font:16px sans-serif"><h2>Opaque text, transparent background</h2><button>Opaque control</button></body></html>`, { headers: { "content-type": "text/html" } });
    });
    const win = new BrowserWindow({ show: false, width: 1000, height: 600, useContentSize: true, webPreferences: { contextIsolation: true, nodeIntegration: false, backgroundThrottling: false } });
    await win.loadFile(join(dir, "index.html"));
    const js = code => win.webContents.executeJavaScript(code);
    const delay = ms => new Promise(resolve => setTimeout(resolve, ms));
    for (let attempt = 0; attempt < 100; attempt++) {
      if (await js("document.querySelectorAll('iframe').length===3 && typeof window.ask==='function'")) break;
      await delay(50);
    }
    await delay(300);
    const ask = (index, method, params = {}) => js(`window.ask(${index},${JSON.stringify(method)},${JSON.stringify(params)})`);
    const cards = () => js(`Array.from(document.querySelectorAll('.plugin-canvas-card')).map(card=>({alpha:card.style.getPropertyValue('--plugin-background-alpha'),opacity:getComputedStyle(card).opacity,translucent:card.classList.contains('plugin-canvas-card--translucent'),header:getComputedStyle(card.querySelector('header')).backgroundColor}))`);
    const pixel = (picture, x, y) => [...picture.toBitmap().subarray((y * picture.getSize().width + x) * 4, (y * picture.getSize().width + x) * 4 + 3)];
    const capture = async name => {
      await delay(80);
      const picture = await win.webContents.capturePage();
      await writeFile(join(dir, name + ".png"), picture.toPNG());
      return picture;
    };
    const results = [];
    assert.equal((await ask(0, "host.getContext")).value.capabilities.canvasAppearance, true);
    assert.equal((await ask(2, "host.getContext")).value.capabilities.canvasAppearance, false);
    const before = await capture("before");
    assert.equal((await ask(0, "canvas.setAppearance", { backgroundAlpha: 0 })).ok, true);
    await delay(50);
    assert.equal((await cards())[0].alpha, "0");
    assert.equal((await cards())[1].alpha, "1");
    const transparent = await capture("transparent");
    assert.notDeepEqual(pixel(before, 200, 320), pixel(transparent, 200, 320));
    // Both positions have the same wallpaper phase (x-y is equal), outside all cards.
    assert.deepEqual(pixel(transparent, 200, 320), pixel(transparent, 460, 580));
    assert.deepEqual(pixel(transparent, 400, 60), pixel(transparent, 920, 580));
    let opaqueTextPixels = 0;
    for (let y = 100; y < 150; y++) for (let x = 30; x < 430; x++) {
      if (pixel(before, x, y).every(channel => channel === 255)) {
        assert.deepEqual(pixel(transparent, x, y), [255, 255, 255]);
        opaqueTextPixels++;
      }
    }
    assert.ok(opaqueTextPixels > 50, "foreground text retains its opaque white pixels");
    results.push("alpha 0 exposes wallpaper behind both body and header; sibling unchanged");
    assert.equal((await ask(0, "canvas.setAppearance", { backgroundAlpha: 0.35 })).ok, true);
    await delay(50);
    assert.equal((await cards())[0].opacity, "1");
    await capture("translucent");
    results.push("fractional alpha paints with card opacity 1");
    for (const params of [{ backgroundAlpha: -1 }, { backgroundAlpha: 2 }, { backgroundAlpha: "0" }, {}, { backgroundAlpha: 0, instanceId: "second" }]) {
      assert.equal((await ask(0, "canvas.setAppearance", params)).ok, false);
    }
    assert.equal((await ask(2, "canvas.setAppearance", { backgroundAlpha: 0 })).ok, false);
    assert.equal((await cards())[0].alpha, "0.35");
    results.push("invalid values, cross-card selectors and HOME requests reject");
    await js(`window.postMessage({source:"canvastty-plugin",type:"request",requestId:"spoof",method:"canvas.setAppearance",params:{backgroundAlpha:0}},"*")`);
    await delay(50);
    assert.equal((await cards())[0].alpha, "0.35");
    results.push("messages from outside the owning iframe are ignored");
    await js("document.querySelector('iframe').src=document.querySelector('iframe').src");
    await delay(300);
    assert.equal((await ask(0, "host.getContext")).value.capabilities.canvasAppearance, true);
    assert.equal((await cards())[0].alpha, "0.35");
    results.push("iframe reload retains the owning card's appearance");
    await js("window.setZoom(0.25)");
    await delay(50);
    assert.equal(await js("getComputedStyle(document.querySelector('.plugin-canvas-card__summary')).backgroundColor"), "rgba(0, 0, 0, 0)");
    await capture("summary");
    await js("window.setZoom(1)");
    assert.equal((await ask(0, "canvas.setAppearance", { backgroundAlpha: 1 })).ok, true);
    const restored = await capture("restored");
    assert.deepEqual(pixel(before, 200, 320), pixel(restored, 200, 320));
    assert.deepEqual(pixel(before, 400, 60), pixel(restored, 400, 60));
    assert.equal((await cards())[0].translucent, false);
    results.push("summary has no opaque cover; alpha 1 restores original header and body pixels");
    await ask(0, "canvas.setAppearance", { backgroundAlpha: 0 });
    await js("window.remount()");
    await delay(100);
    assert.equal((await cards())[0].alpha, "1");
    results.push("recreated card starts with its original background");
    await writeFile(join(dir, "results.json"), JSON.stringify({ passed: true, results }, null, 2));
    console.log("PASS canvas appearance smoke: " + results.join("; "));
    console.log("Evidence: " + dir);
    win.destroy();
    clearTimeout(deadline);
    app.exit(0);
  } catch (error) {
    console.error(error);
    clearTimeout(deadline);
    app.exit(1);
  }
  })();
}
