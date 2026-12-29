# Native agent orchestration from the CLI

CanvasTTY can expose an opt-in local control endpoint so an orchestrator can create native Codex windows, send tasks, observe lifecycle, read results and interrupt its own turns without taking the user's mouse, keyboard, clipboard or focus.

## Orchestrator sessions: the canvastty_agents tools

A session launched from the desktop with the **Orchestrator** role gets the `canvastty_agents` MCP server. Its tools, in the order an orchestrator uses them:

| Tool | What it does |
| --- | --- |
| `list_providers` | Lists provider IDs, names, installation and availability, sign-in state, subagent and orchestrator support, profiles, model IDs and reasoning efforts, and plugin launch options (`launchOptions` and `launchOptionTools`, including account tools such as `list_routes`). `id` is the exact `spawn_agent.provider` value. The CLI registry resolves `installed` at startup and on recheck. `signIn` comes from the last usage check and can be `ok`, `signed_out`, `expired` or `unknown`. Listing providers never requests credentials or starts a usage check. When the host authorizes an [OpenShell workspace](container-targets.md), `openShell.sandboxes` comes from a read-only gateway query. A local `installed` value of `false` still allows a workspace launch. |
| `spawn_agent` | Launches a subagent. Pass `sandbox` with an OpenShell name or `auto` to use the workspace defaults, or `target` for an approved saved profile. Local launches require an absolute `cwd` and a `provider` ID from `list_providers`. Optional `model` and `effort` apply to this card and survive restart and restore. CanvasTTY leaves the CLI configuration unchanged. If a subagent exits, `wait_for_agent`, `observe_agent` and `get_agent_result` report its last screen lines in `exitLines`. |
| `wait_for_agent` | `{ sessionId, timeoutSeconds ≤ 600 }` (default 55). For an orchestrator other than Claude Code a call returns after at most 50 seconds, because its MCP client (Codex, OpenCode and others) ends a tool call after about 60 seconds; `timeout` then means the subagent is still running, with its progress in the plain-text output. Returns when the subagent is `idle` (after a prompt: only once a turn that started after the latest delivered prompt has ended, so the CLI's startup idle does not count), `needs_approval` (once per prompt: a later wait on the same prompt waits for the person's answer instead of returning it again, while a new request, even one right after the person answered the last, returns as soon as its prompt is on the screen, or after about a second if the screen does not change), `done`/`failed` (exited), `quiet` (reports no status and its screen stopped changing), `closed`, or on `timeout`, with `status`, `exitCode`, `waitedMs` and the end of the subagent's screen as masked plain text (as `get_agent_result`). Only this orchestrator's own subagents; it stops at once when the call is canceled or the orchestrator disconnects. |
| `get_agent_result`, `observe_agent` | `get_agent_result`: `answer`, the final reply of the subagent's last turn as the agent itself reported it (Codex through its Stop hook, OpenCode through CanvasTTY's plugin reading the session's last assistant message at `session.idle`; at most 4,096 characters with the end kept, masked, in memory only and cleared when a prompt is submitted or the next turn starts), plus `status`, the exit state and the end of the subagent's screen as masked plain text (a headless terminal renders the redraws of a full-screen TUI such as OpenCode from the last 64 KiB of masked output, so no control sequences remain; `wait_for_agent` returns the same). Other providers have no `answer`: read that text. `observe_agent`: the current status and the end of the screen as the same plain text (at most `maxChars`). |
| `send_to_agent`, `cancel_agent`, `list_agents` | Follow-up prompts, disposing a subagent, listing this session's subagents. `send_to_agent` is refused while the subagent is `needs_approval` (any CLI's own approval or permission prompt: Claude Code, Codex, Grok, Kimi, Qwen, Hermes, OpenCode's permission and question prompts): what it typed (or its Enter) would answer the person's prompt. |

### Local models and reasoning effort

Use `list_providers` (MCP) or `providers` (control CLI). If the person names a model, copy the exact ID from `model.known` when available. `model.format` describes the CLI syntax. The provider's `efforts` list covers all its models. For a particular model, use `model.effortsByModel[id]` when present. Omit both options to keep the CLI defaults.

- For Codex, CanvasTTY reads visible model IDs and reasoning levels from the selected account's `CODEX_HOME/models_cache.json` (normally `~/.codex/models_cache.json`). `model.knownAt` records when the catalog was fetched. For example, use `model: "gpt-6.3-astra"` with `effort: "persistent"` only when that ID lists the level. Codex receives `--model` and `-c model_reasoning_effort`. An effort supplied alone is checked against the top-level model in the account's `config.toml` when known.
- OpenCode uses `provider/model` IDs. CanvasTTY runs `opencode models` in the background with a five-second timeout and refreshes the listing after ten minutes. Listing providers never waits for the command.
- Codex, Claude, Qwen, Kimi (aliases), OpenCode, Grok, OMP, Pi and Cursor accept `--model`. Hermes, MiniMax, Devin and Antigravity choose models elsewhere. Claude and Grok accept `--effort` and `--reasoning-effort`, respectively.

Both launch paths reject an unknown local ID before opening a card and suggest up to five close matches. Unsupported model and effort pairs return the model's allowed levels. If the catalog is unavailable, the CLI resolves the model. Local catalogs do not apply to container targets. Codex launches with plugin options, plugin environments or custom model providers can use a different backend, so the CLI resolves those models too.

### Subagent profiles

`spawn_agent` takes an optional `profile` from the provider's `profiles` in `list_providers`; the [launch-mode matrix](agent-launch-modes.md) explains each mapping. A subagent never gets more than its orchestrator: plan/readOnly < normal/ask/askCached < acceptEdits/dontAsk < auto/autonomous, and never YOLO. Asking for more is refused with the reason. Without `profile` it inherits its orchestrator's profile, or a supported profile no higher than it. If none exists, launch is refused rather than falling back to a higher mode. A YOLO orchestrator's subagents run in auto at most. The answer and card show the actual profile (`profile`, `profileInherited`).

### OpenCode auto

OpenCode's native `--auto` skips approvals, so CanvasTTY's supervised auto profile instead uses a per-run `OPENCODE_CONFIG_CONTENT` (nothing is written to `~/.config/opencode`). The rules go under `agent.build`, OpenCode's default agent, which OpenCode appends after the top-level rules (the last matching rule wins), so the person's own rules for every other tool stay as they are:

- `read`, `glob`, `grep`, `list`: allowed, except `.env` files, which still ask (OpenCode's own default).
- `edit` (OpenCode's edit, write and patch tools): allowed.
- `bash`: allowed only while CanvasTTY's base protection is on and its guard runs in that OpenCode, so hard denies still deny before OpenCode's own check. With base protection off (or no guard), auto still asks before every shell command: it never grants more than the person chose. This is decided at launch; restart the card after changing base protection.
- `external_directory` is untouched: anything outside the project folder asks as before (each tool checks it first).
- The person's own deny and ask rules for these tools (global and project `opencode.json(c)`, `OPENCODE_CONFIG`, the inline config) are appended after the auto rules, so they still win: auto never allows what the person denied or wanted to be asked about.

A launch contributor that puts OpenCode on another model keeps `bash` asking, like accept-edits for the other CLIs. In a subagent's card that ask goes to the person as every subagent's prompt does:

- CanvasTTY's guard sees the command first. A decision service's deny fails the call with its reason before OpenCode asks; an allow from a plugin the person let allow answers OpenCode's prompt once. Neither leaves a prompt waiting.
- With no verdict, OpenCode's own prompt stays. The card turns `needs_approval`, which puts it in Needs attention (and the notification, when it is on). Its row opens the card, where the person answers the prompt OpenCode shows for that exact call.
- The orchestrator's `wait_for_agent` returns `needs_approval` with the prompt in `output`. It cannot answer it: `send_to_agent` is refused while the subagent waits, and a second `wait_for_agent` waits for the person's answer, then for the subagent's turn to end.

The control CLI's `create --profile` accepts `auto`, `normal`, `ask`, `askCached`, `acceptEdits`, `dontAsk`, `autonomous`, `plan`, `readOnly`, and `yolo`, where the provider supports them. See the [complete launch-mode matrix](agent-launch-modes.md) for native mappings and restrictions. From the person's own terminal it defaults to YOLO, which needs the person's acknowledgement for that CLI; subagents never receive YOLO.

The workflow is `list_providers` → `spawn_agent` (one per part) → `wait_for_agent` → `get_agent_result`. Agents should not explore the filesystem for agent CLIs or their configuration; the MCP server's instructions, the tool descriptions and the refusal messages say so.

The control CLI below is a separate surface for automation; `providers` is its equivalent of `list_providers`.

## Delegation rules

The core applies these to every way an agent can start another one: `spawn_agent`, an orchestrator's control connection (`create` below), a saved subagent that is restored, and a restart. No agent-facing tool can change them.

| Rule | What it guarantees |
| --- | --- |
| Profile ceiling | A subagent's profile is at most its orchestrator's, never YOLO. A saved subagent whose record says more is restored with its orchestrator's ceiling. |
| Project folder | A subagent's `cwd` must be the folder the person chose for the agent it descends from, or a folder inside it, compared as real paths in both Unicode spellings (NFC and NFD name the same folder on macOS). `/`, the home folder or another project is refused: "A subagent works only inside this project's folder …". A relative `cwd` is taken from the orchestrator's folder. |
| Limits | At most `orchestrationMaxDepth` levels of subagents below the agent the person started (2 by default) and `orchestrationMaxSubagents` live subagents in one orchestration, all levels together (8 by default). Only the person sets them, in Settings → Agents. Exited subagents do not count. |
| Plugin launch options | `launchOptions` from an orchestrator reach only plugins that declared `launch.delegable: true`; everything a plugin contributes still passes the core-owned flag and configuration checks (no permission, sandbox, hook or bypass flags, no OpenCode/Kimi configuration that sets approvals). |
| YOLO | Enforced in the main process: only for a CLI the person acknowledged YOLO for in the launcher, never for a subagent, never from an orchestrator's control connection; a plugin with `sessions:launch` needs the same acknowledgement. |
| Isolation | Every subagent and every agent a plugin starts runs inside agent isolation (below) when it is on; where there is no layer, a subagent runs in normal (it asks) and its card says why. |
| Provider keys | A subagent and every card a plugin starts (a plain terminal card included) inherit only an allowlist of the person's environment (path, home, locale, terminal, temporary and XDG base folders, proxy and certificate variables, the CLIs' home folders): no provider API key (`OPENAI_API_KEY`, `ANTHROPIC_API_KEY`, …), token (`GH_TOKEN`, `CLAUDE_CODE_OAUTH_TOKEN`, …), cloud credential, admin key, CanvasTTY credential (`CANVASTTY_GITHUB_TOKEN`) or OpenCode inline config, also not through the configuration CanvasTTY adds for the launch. A key it needs comes from a launch contribution's `secretEnv`, or the person lists the variable in `CANVASTTY_AGENT_PASS_ENV`. Orchestrators cannot start plain terminal cards. See [installing-and-security.md](installing-and-security.md#agent-protection-layers). |
| No settings | The `canvastty_agents` tools and an orchestrator's control connection cannot change settings, base protection, profiles, plugin trust or isolation. |

## Agent isolation

Settings → Agents → Agent isolation (off by default for new profiles; existing choices are preserved) wraps an agent's whole process tree (the CLI, its commands, its MCP servers and hooks) in an operating-system layer. When enabled, it applies to every subagent, every agent a plugin starts, and every agent in a profile other than normal (manual), whoever launched it. Inside it:

- files can be written only in the project folder (both spellings), the launch's own temporary folder (`TMPDIR`), the CLI's own state, configuration and cache folders, and the npm/bun caches; the project's git hooks and an existing repository's git config, and the CLI's own permission settings files (`~/.codex/config.toml`, `~/.claude/settings.json`, OpenCode's config) are not writable;
- SSH, cloud and package-registry credentials, other CLIs' folders (their credentials) and CanvasTTY's own tokens, secret stores, account homes and launch files are unreadable, except what this launch was handed (its own control connection, its account home);
- no other process can be signalled, no app opened through Launch Services, no Apple events sent (osascript driving Terminal), no preferences written through cfprefsd, no launchd job submitted, and Unix sockets reach only DNS, syslog, the launch's own folder and CanvasTTY's token-checked gateways (not Docker, tmux or an SSH agent);
- network and the keychain's services work as before: the CLI reaches its provider and reads its own sign-in.

The agent gets `CANVASTTY_ISOLATION` explaining the rule, so "Operation not permitted" outside it is understood rather than worked around. macOS uses `sandbox-exec` with a profile generated per launch; Linux uses bubblewrap (`bwrap`) when it is installed (read-only root, the same writable folders, empty tmpfs over what may not be read, its own PID namespace, the user runtime folder hidden). Windows has no layer yet. Where there is no layer (Windows, Linux without bubblewrap) a subagent runs in normal (it asks) and a CLI without an auto mode of its own gets no auto; the card shows the reason. Turning isolation off is the person's opt-in: subagents then keep their profile without the layer. The layer fails closed: when it cannot be set up the launch is refused with the reason, never started without it.

Nested sandboxes: macOS refuses to start a sandbox inside another one (`sandbox_apply: Operation not permitted`, measured with `codex sandbox` inside the layer). Inside the layer the CLIs' own sandboxes are therefore switched off and the layer contains their commands instead, while their approval behaviour stays: Claude Code gets its permission mode without its sandbox block; Codex gets `--sandbox danger-full-access --ask-for-approval on-request` plus, in auto, the reviewer `--approve-for-me` uses (`-c approvals_reviewer="auto_review"`; `--approve-for-me` itself cannot be combined with `--sandbox`), never its bypass flag. Commands therefore run at once instead of failing first. In plan the layer keeps the project read-only. Outside the layer each CLI keeps its own sandbox. Files are at least as protected as by the CLIs' sandboxes, reads more; network is the difference: the CLIs' sandboxes block it for commands, the layer does not.

Claude Code keeps its sign-in in the macOS login keychain and rewrites that file when it refreshes the sign-in (the Security framework writes a temporary sibling and renames it over the keychain, inside the process). A Claude launch inside the layer may therefore write that one file (`~/Library/Keychains/login.keychain-db` and its temporary siblings), so a refreshed sign-in is saved and later sessions keep working. Reading other keychain items is still decided by each item's access list (and the keychain prompt), not by the layer; the tradeoff is that such an agent could damage or replace the login keychain file itself. No other CLI and no other file in that folder is writable.

After an isolated session ends, is closed or is restored after a quit, CanvasTTY audits the repositories under its folder whose git folder changed: config keys and files git would execute outside the layer (`core.hooksPath`, filter and diff drivers, `fsmonitor`, `!` aliases, hooks, `info/attributes`) are listed in a notice, and the person can neutralize them or keep them. See [Installing and security](installing-and-security.md#agent-protection-layers).

## Plugin environments

A plugin environment declares in its manifest what it keeps (`keeps`): `launch` (the launch's arguments and environment reach the agent unchanged, so CanvasTTY's hooks and the profile's per-run settings work there), `isolated` (it does not run on this computer's files: a container or a remote host) and `confines`. Without `launch`, any profile but normal is refused and the card says that base protection and CanvasTTY's hooks do not reach the agent there. An `isolated` environment is not wrapped again (its own boundary applies; the card says so); a local one (a worktree) runs inside the layer with the worktree as its project.

## Enable and connect

Turn on Settings → Agents → "Agent orchestration endpoint" (`agentControlEnabled`, off by default; it starts and stops the endpoint without a restart). New agents and orchestrators receive `CANVASTTY_CONTROL_CONNECTION` (a role-scoped connection) and `CANVASTTY_CONTROL_CLI` (the bundled CLI path) at launch. For CI smoke, start the app with `--agent-control` or set `CANVASTTY_AGENT_CONTROL=1` for that invocation to force the endpoint on regardless of the setting. From a source checkout:

```sh
CANVASTTY_AGENT_CONTROL=1 npm run dev
```

This does not modify global settings or enable a network listener. A currently running app without this flag must be restarted by its user before the endpoint is available. Agent lifecycle hooks must be enabled in CanvasTTY.

The app prints `CANVASTTY_AGENT_CONTROL_READY` with its connection descriptor path. The CLI discovers the normal `canvastty/agent-control/connection.json` under the platform's application-data directory. For another user-data directory, pass `--connection <path>` or set `CANVASTTY_CONTROL_CONNECTION`.

Use `npm run control -- <arguments>` or `node scripts/canvastty-control.mjs <arguments>` in the repository. Packaged builds include the same script at `resources/agent-control/canvastty-control.mjs` and the skill at `resources/agent/orchestrator/SKILL.md`. The CLI needs a Node version compatible with the repository. CanvasTTY does not install Codex.

## An orchestrator's control connection

A session launched with the Orchestrator role gets its own control connection (`CANVASTTY_CONTROL_CONNECTION` names a descriptor in a folder of its own), never the app-wide one, which stays the person's. Through it `create` makes a subagent of that orchestrator under every delegation rule above (without `--profile` it gets the orchestrator's profile), the other commands see only what it created, and theme or settings commands are refused. Closing or restarting the orchestrator withdraws the connection.

## Workflow

```sh
node scripts/canvastty-control.mjs providers
node scripts/canvastty-control.mjs open --cwd /absolute/project
node scripts/canvastty-control.mjs open --sandbox auto
node scripts/canvastty-control.mjs create --sandbox "$SANDBOX_NAME"
node scripts/canvastty-control.mjs open --provider codex --cwd /absolute/project
node scripts/canvastty-control.mjs open --provider codex --thread "$THREAD_ID" --cwd /absolute/project
node scripts/canvastty-control.mjs create --provider codex --cwd /absolute/project --title "Parser fix" --yolo
node scripts/canvastty-control.mjs screen SESSION_ID
node scripts/canvastty-control.mjs send SESSION_ID --prompt-file task.md
node scripts/canvastty-control.mjs status SESSION_ID
node scripts/canvastty-control.mjs result SESSION_ID --after 0
node scripts/canvastty-control.mjs interrupt SESSION_ID
```

With agent control enabled, ordinary agents can run `node "$CANVASTTY_CONTROL_CLI" open` or `providers` using their private grant. The person gets an interactive card. A new card uses the normal profile. For a Codex conversation, pass its exact UUID and working directory. A running card with that ID is reused. The caller cannot type into the opened card or read its output through this grant.

Output is JSON; `--json` is accepted explicitly too. `providers` lists the agents CanvasTTY can create workers for (the same entries as `list_providers`, without plugin launch options); an unknown `--provider` is refused with a pointer to it. `create --model <id> --effort <level>` sets the worker's model and reasoning effort like `spawn_agent`. Save the returned session ID. For each send, use its returned `resultRevisionBefore` as `result --after`, rather than repeatedly using zero.

From the person's own terminal, `create` defaults to **YOLO** and passes Codex's real `--dangerously-bypass-approvals-and-sandbox` flag, only for a CLI the person acknowledged YOLO for in the launcher (otherwise it is refused with that reason); inside agent isolation (below) YOLO still cannot write outside the project. Workers can edit files and run tests. Their global settings are unchanged. Specify `--profile normal` to use the ordinary provider configuration instead, or `--profile auto` (Codex, Claude Code, Grok) for the CLI's own auto mode inside its sandbox (see [Launch contributors](plugins.md#launch-contributors-launchcontribute)). Scope tasks and external actions explicitly: full access is not filesystem isolation. A control API with no deletion command does not prevent a full-access model from deleting files. Base protection (Settings → Agents, off by default), when enabled, refuses elevation, pipes into a shell, disk commands, and writes or deletes outside the working folder before the tool call runs, YOLO included; it is a guard through the agent's own hook, not a sandbox. Screens, results and failure details returned to a controller are masked for known keys and common key shapes.

The backend uses `TerminalManager` and the existing native provider path. `cwd`, title and profile apply at creation. YOLO is retained by ordinary native restart/restore. Creation does not activate a canvas window or request UI focus.

The default private controller file is next to the connection descriptor. Use a separate `--client-file <path>` for independent orchestrators, and use the same file on each command belonging to one orchestration. It is a credential, not an artifact to commit or share.

## States and results

- `status` returns the native session state plus the controller-submitted turn, if any.
- Before its first prompt a ready provider can still report `unavailable`; inspect `screen`. Startup/authentication/trust menus require resolution before tasks. Task delivery never doubles as menu confirmation.
- `send` accepts at most 16,000 characters of task text. It rejects slash commands, terminal control sequences and input while a submitted turn is active. It does not offer automatic permission approval.
- A successful send confirms a PTY write. Native `send` returns a `receipt`; MCP and plugin sends return `delivery`. Its `stage` is `not-written`, `pasted`, or `submitted`; `acceptance` is `confirmed` only after an observed submission hook or a new native working transition. `reason` explains a partial or unconfirmed delivery. `status`, MCP observation and wait results expose the latest receipt. Never retry text or Enter blindly after a partial write.
- A result becomes fresh only after a corresponding working-to-idle lifecycle transition. Provider turn IDs, when present, reject stale completion signals.
- `resultRevision` counts completed observations. A previous completed answer is kept separate from the active turn. `result --after N` returns `fresh: false` until a newer result exists.
- Only controlled Codex sessions opt into the Stop hook's final-message capture. Text is bounded to 4,096 UTF-16 code units, with a `truncated` flag. Ordinary sessions continue reporting lifecycle without capturing their answers.
- `no_result` means a turn became idle without a final-message payload. Inspect files and screen; do not report success from that state alone.
- `interrupt` returns `stopped: false` because Ctrl-C delivery is only a request. Confirm the resulting lifecycle before proceeding.

Human changes to an owned window still matter. Do not submit work while someone is editing its composer. Composer checks recognize Codex, Claude and Kimi 2.x, not arbitrary provider TUIs.

Automated Codex, Claude and Kimi 2.x delivery waits for the current launch's empty composer,
including multiline draft checks. One per-card queue holds the entire operation:
bracketed paste, observation of new text or a new collapsed-paste marker in the active
input field, then a separate submit key using the launch's keymap. Transcript echoes
do not acknowledge a paste. MCP, native control CLI and plugin sends use the same path.
Manual input, cancellation, exit or restart before submission stops further writes.
With Claude Code MCP enabled for a launch, native control sends tasks through that channel without requiring a
terminal composer or matching a placeholder. The shared delivery queue waits for the channel to connect; the CLI
waits for its delivery receipt. Claude's channel confirmation and permission prompts still require the person.
Without MCP, Claude readiness uses native idle, an untouched input field and cursor position rather than hint wording.
An unobserved paste remains `pasted` and blocks a new automatic task until the person
resolves the card; `submit:false` retains an automation-owned draft that can be extended.
Fresh output alone never acknowledges acceptance. Startup output and a previous launch's
screen do not prove readiness.

Codex and Claude root OSC 7501 reports supplement lifecycle hooks; child records do not
change the root state, and `done`/`error` do not imply PTY exit or a captured final answer.
The parser answers capability queries without echoing report content. Hooks retain priority
over Claude title fallback. Codex's unstyled known placeholder requires native idle,
a cursor at the input start and no intervening untrusted input; arbitrary matching drafts
and clipped unstyled hints remain blocked. See the [program status protocol](https://www.superlogical.com/rex/docs/build/program-status).

On macOS/Linux, OpenCode delivery waits for its current launch's alternate-screen then visible-cursor sequence; CLIs without that sequence fail without a write, Windows retains its existing ungated startup behavior, and this startup check does not protect an OpenCode human draft or acknowledge acceptance.

For a visible numbered menu, `screen` returns `interaction.options`, the selected option and a screen revision. After inspecting the choices and confirming the action is within the task's authorization, use `choose SESSION_ID --choice N --revision HASH`. To close an idle menu that explicitly offers Escape, use `dismiss SESSION_ID --revision HASH`. Both commands reject a changed screen, act only on the owned PTY and return delivery receipts; inspect the next screen to confirm the outcome. They do not automatically approve anything. On an orchestrator's own connection they never answer an approval or permission prompt: while the worker is `needs_approval`, or the menu is Codex's own approval prompt (run a command, apply edits, grant permissions or network access, an MCP server's request), `choose`, `dismiss` and `send` are refused with `NEEDS_PERSON` and nothing is written. The person answers it in the card (or a decision service they allowed does, before the CLI asks); the orchestrator tells them what it asks and checks `status` again. Only hooks review (and its "hooks reviewed" notice), the model or rate-limit notice and the update notice stay the orchestrator's to resolve, each recognised by its title right above its own options and by exactly those options, so a title the worker printed elsewhere does not count. In hooks review the orchestrator may only choose "Continue without hooks" or dismiss it: reviewing or trusting the hooks is the person's decision and is refused with `NEEDS_PERSON`. `choose` and `dismiss` on any other Codex menu (folder trust, a permissions change, an approval worded in a way CanvasTTY does not recognise) are refused with `NEEDS_PERSON` the same way, so a new or unrecognised prompt fails closed. The person's own connection (the app-wide descriptor) is unchanged. `interrupt` still stops the orchestrator's own submitted turn: stopping is not an answer, and the asked call does not run.

Codex may show **Hooks need review** on first launch or after the bundled lifecycle helpers change. The person reviews the listed commands and decides whether to trust them; an orchestrator may continue without them. This is a separate startup step from selecting YOLO and is never dismissed by submitting a task. Controlled launches disable Codex's terminal animations for stable composer detection; ordinary sessions keep their configuration.

## Retry and ownership

Each CLI response or request failure includes its request ID. After an ambiguous transport failure, inspect status and retry identical input with `--request-id <same-id>`. Reusing an ID for different input fails. Definite validation refusals remain associated with that ID; after correcting the cause, use a new ID.

Receipts are retained for the app instance, with a 4,096-mutation limit instead of silently evicting deduplication records. At most 32 controlled sessions are held at once. Closing an owned window releases its live slot. The API has no close/delete command.

Controllers can access only sessions they created. Manually opened windows and other controllers' sessions cannot be read or controlled. A native restart changes the session generation and invalidates its old grant. An app restart rotates the control instance and token; use a new client file. Restored canvas windows are not automatically adopted by a new controller.

## Local transport

Unix uses a mode-0600 socket in a private temporary directory. Windows reuses the existing current-user-only named-pipe host. Discovery and controller credentials are private files; tokens are not command-line arguments or returned in CLI output. No TCP, remote debugging, renderer evaluation or browser session credentials are used.

This is a local-user trust boundary, not protection against another process already able to read that user's private credential files. Do not expose the descriptor, token or client file to plugins, other accounts or public repositories. API results and screens can contain the controlled task's private data.

## Validation

```sh
npm test
npm run typecheck
npm run build
node scripts/smoke-agent-control.mjs --live --cwd /already/trusted/test-directory --artifacts /private/acceptance-directory
```

The opt-in live smoke uses the actual CLI client, native PTY, installed Codex and authenticated lifecycle/result hooks. It asks Codex to create and edit one uniquely named proof file, independently verifies its bytes, and retains evidence. It never launches or controls the user's desktop window. It uses the existing Codex authentication and consumes provider usage. Platform claims require a run on that platform; Unix unit tests do not prove Windows behavior.

The smoke prints its session ID and private connection/client paths at startup. If a startup menu blocks it, inspect that session with the CLI using those paths and resolve only reviewed, authorized choices. The smoke waits up to two minutes for a ready composer; it does not silently trust hooks or approve permissions.
