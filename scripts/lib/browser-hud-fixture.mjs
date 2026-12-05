export function browserHudFixtureHtml({ localVideo = false } = {}) {
  return `<!doctype html><html lang="en"><meta charset="utf-8">
    <title>CanvasTTY HUD fixture</title>
    <style>
      html, body { margin: 0; min-height: 2400px; background: #9850af; }
      ::-webkit-scrollbar { width: 20px; }
      ::-webkit-scrollbar-track { background: #15232a; }
      ::-webkit-scrollbar-thumb { background: #eedd33; border: 2px solid #15232a; }
      label, output { position: fixed; color: white; font: 16px system-ui; margin: 0; }
      label { top: 18px; left: 24px; }
      output { top: 48px; left: 24px; padding: 4px; background: #242126; }
      video { position: fixed; top: 96px; left: 24px; width: min(85vw, 800px); max-height: 72vh; background: #272029; }
      #window-drag-probe::before { content: ""; app-region: drag !important; }
    </style>
    <label>Message <input id="message"></label>
    <output id="events"></output>
    <div id="window-drag-probe" hidden style="app-region: drag !important"></div>
    ${localVideo ? '<video controls muted loop playsinline preload="metadata" src="video.mp4"></video>' : ""}
    <script>
      const video = document.querySelector("video");
      const output = document.querySelector("#events");
      window.hudSmoke = { clicks: 0, keys: 0, documentId: crypto.randomUUID() };
      const dragProbe = document.querySelector("#window-drag-probe");
      const shadow = dragProbe.attachShadow({ mode: "closed" });
      shadow.innerHTML = "<style>span { app-region: drag !important; }</style><span></span>";
      const regionMode = (element, pseudo) => getComputedStyle(element, pseudo).getPropertyValue("app-region");
      hudSmoke.dragRegions = {
        element: regionMode(dragProbe),
        pseudo: regionMode(dragProbe, "::before"),
        shadow: regionMode(shadow.querySelector("span"))
      };
      const update = () => {
        const quality = video?.getVideoPlaybackQuality();
        output.value = "Page clicks " + hudSmoke.clicks + " · Page keys " + hudSmoke.keys + " · Scroll "
          + Math.round(scrollY) + (quality ? " · Video frames " + quality.totalVideoFrames
          + " · Dropped " + quality.droppedVideoFrames : "");
      };
      for (const event of ["pointerdown", "keydown"]) {
        addEventListener(event, () => {
          hudSmoke[event === "pointerdown" ? "clicks" : "keys"]++;
          update();
        });
      }
      addEventListener("scroll", update, { passive: true });
      if (video) video.addEventListener("timeupdate", update);
      update();
    </script></html>`;
}
