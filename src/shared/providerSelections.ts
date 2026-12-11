import type { AgentProviderId, AppSettings } from "./contracts";

export function filterUnavailableProviders(settings: AppSettings, available: ReadonlySet<AgentProviderId>): AppSettings {
  const filtered = {
    ...settings,
    homeLauncherProviders: settings.homeLauncherProviders.filter((provider) => available.has(provider)),
    homeLimitProviders: settings.homeLimitProviders.filter((provider) => available.has(provider)),
    canvasLauncherItems: settings.canvasLauncherItems.filter((provider) => provider === "terminal" || available.has(provider)),
    radialLauncherItems: settings.radialLauncherItems.filter((provider) => (
      provider === "terminal" || provider === "note" || provider === "browser" || provider === "settings" || available.has(provider)
    ))
  };
  return providerSelectionsChanged(settings, filtered) ? filtered : settings;
}

function providerSelectionsChanged(before: AppSettings, after: AppSettings): boolean {
  return before.homeLauncherProviders.length !== after.homeLauncherProviders.length
    || before.homeLimitProviders.length !== after.homeLimitProviders.length
    || before.canvasLauncherItems.length !== after.canvasLauncherItems.length
    || before.radialLauncherItems.length !== after.radialLauncherItems.length;
}
