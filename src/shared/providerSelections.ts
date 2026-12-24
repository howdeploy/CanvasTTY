import type { AgentProviderId, AppSettings } from "./contracts";
import { hasConfiguredAccountCli } from "./agentAccountProfiles.ts";

export function filterUnavailableProviders(settings: AppSettings, available: ReadonlySet<AgentProviderId>): AppSettings {
  const launchable = (provider: AgentProviderId) => available.has(provider)
    || hasConfiguredAccountCli(settings.agentAccountProfiles, provider, "launcher")
    || settings.containerTargets?.some(target => target.provider === provider);
  const filtered = {
    ...settings,
    homeLauncherProviders: settings.homeLauncherProviders.filter(launchable),
    homeLimitProviders: settings.homeLimitProviders.filter((provider) => available.has(provider)
      || hasConfiguredAccountCli(settings.agentAccountProfiles, provider, "limits")),
    canvasLauncherItems: settings.canvasLauncherItems.filter((provider) => provider === "terminal" || launchable(provider)),
    radialLauncherItems: settings.radialLauncherItems.filter((provider) => (
      provider === "terminal" || provider === "note" || provider === "browser" || provider === "settings" || launchable(provider)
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
