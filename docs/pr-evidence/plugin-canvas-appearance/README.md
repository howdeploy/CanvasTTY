# Plugin canvas appearance

Captured with `npm run smoke:plugin-appearance` in an isolated Electron profile.
The harness renders the real `PluginCanvasCard` and `PluginFrame`, serves the actual
SDK, and uses synthetic plugin content over a striped background. No accounts,
tokens, application sessions or installed plugins are involved.

| Original | First card at background alpha 0.35 |
| --- | --- |
| ![Original backgrounds](before.png) | ![Translucent first card](after.png) |

The second card remains opaque. The unframed content below the cards is the HOME
fixture used to verify that this surface rejects canvas appearance requests.
The smoke test also checks alpha 0 and 1 against captured pixels, opaque foreground
text pixels, sender validation, rejected parameters, reload, summary and recreation.
