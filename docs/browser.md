# Built-in browser and audit log

[English](browser.md) · [Русский](browser.ru.md) · [简体中文](browser.zh-CN.md) · [Docs home](README.md)

CanvasTTY `1.0.2` exposes its built-in browser from HOME as a trusted canvas application. It uses sandboxed Electron `WebContentsView` tabs and one persistent Chromium profile; it is not a runtime-plugin capability.

## Open and use the browser

1. Open **Browser** on HOME. CanvasTTY creates or restores the browser card on the canvas.
2. Use the trusted tab bar and address field for HTTP(S) navigation or search. Back, forward, reload, new-tab, close-tab, and close-all controls stay outside the remote page.
3. Move or resize the card like a terminal. Zooming out below semantic scale replaces the native page with a stable summary; at live scale the page keeps rendering while the camera or card moves.
4. Clicking the live page selects it and restores keyboard focus. The configured single/double-click mode controls only camera focusing. **Settings → Controls → Focus on hover** applies the same delay to terminals and the browser. Clicking empty canvas clears the active application.
5. The downloads panel shows recent progress. JavaScript alert/confirm/prompt dialogs are suspended until the trusted CanvasTTY dialog answers them.

Hiding the browser card does not close its tabs. **Close all** removes the tabs after confirmation. **Settings → Browser → Restore tabs** controls whether safe URLs return after restart.

## Browser settings

| Setting | Behavior |
|:--|:--|
| **Agent access** | Allows CanvasTTY-launched Claude Code, Codex, Kimi, OpenCode, and Hermes sessions to use the typed browser tool surface; enabled by default |
| **Agent indicators** | Shows trusted-chrome badges after an agent actually uses a browser command and cursors only after a real pointer position exists; enabled by default |
| **Restore tabs** | Persists tab order, active tab, and safe restore URLs; enabled by default |
| **Site permissions** | Individual switches for each site. All are off by default |
| **Downloads** | Shows up to six recent downloads and their local progress/status |
| **Browser activity** | Shows the ten most recent in-memory human/agent command results; the runtime buffer is capped at 1,000 events and resets when the app restarts |
| **Clear browser data** | Closes tabs and removes the restored-tab state, site storage and permissions, cache, HTTP auth cache, staged uploads, and the current download list |

For games, open the game in CanvasTTY, go to **Settings → Browser → Site permissions**, select the game's address, and turn on **Pointer lock**. Start or resume the game. Press **Esc** to release the mouse.

Permissions are saved for the selected scheme, host, and port. The list includes open sites and sites with saved permissions. Changes apply to the next request from the main page in the visible active tab. To stop an existing microphone or camera stream, turn off the permission and reload the page.

Clearing browser data does **not** delete the persistent audit log described below.

## Agent access

Only agent sessions launched by CanvasTTY receive a per-launch browser connection. The main process passes a one-use bootstrap capability through the child environment to a bundled stdio MCP helper. Claude and Codex receive per-run CLI arguments, OpenCode receives a launch-only `OPENCODE_CONFIG_CONTENT` MCP entry, Kimi uses a per-run file or recoverable temporary configuration, and Hermes receives a recoverable temporary `mcp_servers.canvastty_browser` entry whose capability fields reference the child environment. Successful authentication rotates the capability to a session-scoped reconnect capability held only in helper memory; duplicate bootstrap authentication is accepted only while the same launch is already connected, and all access is revoked when its PTY ends. Linux/macOS use a current-user Unix socket; Windows uses a bundled native named-pipe host with a DACL for the exact current-user SID. Connecting and sending heartbeats does not mark an agent as active in the browser; presence begins with its first browser command.

The tool surface covers tabs, navigation, observation/read, screenshot, click/hover/type/select/press, scroll/drag, waits, dialogs, downloads, and the calling agent's activity. It does not expose cookies, saved passwords, authorization headers, local/session storage, arbitrary JavaScript, filesystem or shell access, raw CDP, a TCP listener, or a remote-debugging port.

### Keyboard shortcuts and editor text

`browser_press` accepts named keys (`Enter`, `Tab`, `Escape`, `Backspace`, `Delete`, the arrow keys, `Home`, `End`, `PageUp`, `PageDown`, `Space`) and single ASCII letters/digits. Prefix them with `Ctrl` (or `Control`), `Shift`, `Alt`, or `Meta`, separated by `+`: for example `Ctrl+A`, `Ctrl+Enter`, `Ctrl+Shift+ArrowLeft`, or `Meta+A` on macOS. Duplicate modifiers and unsupported keys fail with `INVALID_INPUT`. Modifiers apply to that command only; they are not held between tool calls.

Use `browser_type({ref, text, mode: "replace"})` to replace the full contents of the observed editable field, including CodeMirror with its normal editing key bindings. Use `mode: "insert"` to insert at its current selection. An empty replacement clears the field. The operation uses the native select-all shortcut and editing input so the editor receives changes and can record undo history; it does not assign `textContent`. The editor's own custom shortcut handlers retain control. Read-only, disabled, and noneditable targets are rejected. Without `mode`, legacy behavior remains: ordinary input/textarea contents are selected before typing, while contenteditable receives text at its selection. Always observe the resulting state before deciding what to do next.

The isolated `npm run smoke:browser:editor` fixture tests real Chromium fields and CodeMirror, including Unicode/multiline replacement, shortcuts, submission, undo, and protected targets. It uses a temporary browser profile, not the person's tabs. After upgrading CanvasTTY, restart the agent session to receive the updated MCP schema.

Agent mutations are ordered FIFO per tab, deduplicated by request ID, revision-checked before side effects, rate-limited, bounded by timeouts, and blocked when their required audit attempt cannot be written. Reads can run concurrently; different tabs keep independent mutation lanes.

If the browser view has zero width or height, `browser_observe` returns `VIEWPORT_UNAVAILABLE` instead of a misleading empty list of controls. `browser_screenshot` returns the same retryable error for an empty capture. Bring the Browser card into view, then observe or capture again; reopening the tab is unnecessary. `browser_read_page` can still read document text while no drawable view is available.

An agent's `browser_new_tab` may open its tab in the background in a browser engine a plugin contributes (`engine: "auto"`, the default, when one is installed and running; `"chromium"` forces a normal tab). Such a tab is listed with its `engine`, is never shown, gets no cookies or profile, and moves to Chromium under the same tab id when a screenshot, a bot wall, thin text, a missing capability, an engine crash or showing the tab needs it; the agent's result says so. Tabs the person opens always use Chromium. See [Browser engines](plugins.md#browser-engines-browserengine). A background tab (an agent's own, or one that moved from an engine) can be captured while the Browser card is off-screen; only the tab shown in the card needs the card in view.

## Website and file boundaries

- Remote pages run sandboxed with context isolation and no Node.js or CanvasTTY preload.
- Top-level navigation is limited to canonical HTTP(S) URLs. HTTP(S) popups become internal tabs; privileged/external schemes are rejected.
- Camera, microphone, location, notifications, and clipboard access require individual grants. WebUSB, WebHID, Web Serial, insecure certificate bypass, webviews, client certificates, and HTTP-auth prompts remain blocked.
- Downloads go to a CanvasTTY-managed directory below the user's Downloads folder. Uploads must pass path, file-count, and total-size checks and are copied through a no-follow descriptor into private staging before Chromium receives them.
- Website data can still leave the computer through the website itself. CanvasTTY's local-only boundary is not a privacy promise made on behalf of visited sites.

## Activity feed and persistent audit log

The Settings activity feed is a short-lived operational view. Separately, the main process appends JSONL audit records to:

```text
<Electron userData>/browser/audit/browser-audit.jsonl
```

The active file is created with mode `0600`. Records include actor/provider/session identifiers, operation, attempt/result phase, tab ID, origin without query or fragment, document revisions, duration, outcome/error code, and hashes linking the chain. The log deliberately redacts typed values, page text, screenshots/base64, credentials, authorization/cookie fields, passwords, secrets, tokens, and API keys.

The active file rotates at 100 MB. Rotated files remain chained; files older than 30 days are pruned when the store initializes or rotates. Existing files are verified when the store opens, and an invalid chain makes subsequent appends fail. If an agent mutation's pre-action record cannot be stored, the agent receives `AUDIT_UNAVAILABLE` and the mutation side effect is not executed.

Browser audit records remain local and are not attached to the optional, user-submitted [application problem report](diagnostics.md). The **Clear browser data** button leaves audit evidence intact. To remove it manually, fully quit CanvasTTY first and delete the whole `userData/browser/audit` directory, understanding that this permanently discards the local audit history.

For implementation ownership, read [Architecture](ARCHITECTURE.md). For canvas and interaction invariants, read the [UI contract](UI_CONTRACT.md). For installation paths and other local data, read [Installing, releases, and local data](installing-and-security.md).
