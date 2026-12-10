const host = window.CanvasTTYPlugin;
const slider = document.querySelector("#alpha");
const output = document.querySelector("#value");
const status = document.querySelector("#status");
host.ready();
host.request("host.getContext").then((context) => {
  if (!context.capabilities?.canvasAppearance || !host.canvas?.setAppearance) {
    status.textContent = "Background transparency is unavailable on this host or surface.";
    return;
  }
  slider.disabled = false;
  status.textContent = "100% restores the original window background.";
  slider.addEventListener("input", async () => {
    try {
      await host.canvas.setAppearance({ backgroundAlpha: Number(slider.value) / 100 });
      output.value = `${slider.value}%`;
    } catch (error) {
      status.textContent = error.message;
    }
  });
}).catch((error) => { status.textContent = error.message; });
