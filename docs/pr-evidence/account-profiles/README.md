# Native account profile proof

Captured from the built Electron renderer by
`node scripts/smoke-agent-account-profiles.mjs` on Linux. All accounts, credentials,
paths and percentages are synthetic test fixtures; no real provider requests or
user settings are used. The fixture runs the real LimitsService against two
separate CLI account homes before supplying the resulting snapshots to the UI.

- `native-usage.png`: two independent accounts in the built-in Home limits tile.
- `profiles.png`: named profile management in Agents settings.
- `launcher.png`: native account selection in the existing Codex launcher.
- `account-menu.png`: app-rendered account popup with the selected account and home paths.

The same smoke adds a third profile through the form, saves it, launches the
second account and verifies the request's profile ID and the terminal card badge.
It also checks keyboard selection and name lookup, Home/End, Escape, Tab,
outside/backdrop dismissal, and a scrollable list with long account names in a
smaller, zoomed window. Upward menus stay below the app title bar.

A same-ID home switch is also checked with a held quota response: old percentages
are removed while loading, and the new account quota is shown only after release.
