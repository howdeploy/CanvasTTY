# Agent launch profiles

Open **Settings → Agents → Launch & safety → Launch profiles and CLI paths**.
Choose an agent to see its existing default command, shortcut or wrapper. Leave
the default field empty to use automatic CLI discovery. Expert mode lists all
agents. Codex and Claude Code also accept multiple named launch profiles.

For a named profile, give it a name and enter an executable path, an account
folder, or both. Paths may be absolute or start with `~/`. The executable can
be a wrapper script. A blank executable uses the agent's default launch path.
With only a script, the script manages its own login, and the launcher does
not associate subscription limits with it.

## Separate subscriptions

1. Sign in with the official CLI using a separate home for each account.
   `CODEX_HOME=/absolute/home codex login` or
   `CLAUDE_CONFIG_DIR=/absolute/config claude auth login`.
   Use the equivalent environment-variable syntax on Windows.
2. Select **Add profile**, enter the name and account folder, then save.
3. Open Codex or Claude from the launcher and choose **Launch profile**.
   **Default** keeps the agent's ordinary launch behavior.
4. Enable **Show subscription limits** for each account to include in HOME.
   If any profiles specify a folder, HOME lists the enabled accounts for that
   agent. To include the default account there too, add its home as a profile.

CanvasTTY uses `CODEX_HOME` for Codex and `CLAUDE_CONFIG_DIR` (including its
credential-store location) for Claude. It does not import, copy or rotate logins.
For named subscription profiles, inherited provider API keys, OAuth-token overrides
and backend-URL environment variables are excluded from the launched process.
Default and script-only launches retain the existing environment behavior.
Custom scripts must honor the selected home environment variables. If the existing
provider override is a proxy wrapper, select the official CLI executable explicitly
for a native subscription profile.

A running card stores a snapshot of its profile. Editing or removing the settings
entry affects new launches. Restarting or restoring an existing card retains its
original account home. A malformed saved account is not restored onto the default
account. A same-provider subagent inherits its parent's account. Agents and plugins
cannot select another account through the person-only profile field. Agent isolation
hides other configured account homes, including homes retained by
open cards after a profile is edited or removed. Local profiles
are not handed to remote/container environments. In Duo the host owns the account
catalog. Both the host and a guest with workspace management permission can choose
a host profile using the same picker. HOME paths and executable settings stay on
the host. A profile removed, disabled or changed while the picker is open must
be selected again. Older Duo hosts only support the default route.
Isolated profiles need separate, non-overlapping account directories. Use sibling
homes such as `~/.codex-work` instead of nesting one account inside another.

Quota reads have separate credential scopes, caches, stale values and backoff per
profile. Renaming a profile changes its label without resetting quota or retry state.
Duo guests see the host's enabled Usage rows from its cached quota snapshot; peer
updates do not trigger quota requests or substitute guest-local accounts.
Disabling a profile's Usage stops its quota reads. Failed or unsupported
quotas remain unavailable, rather than displaying zero. The tile retains its existing
preference for the longest reported quota window and scrolls when multiple accounts
need more room. Usage history and companions keep their existing default-account feed; this does
not add accounting-log discovery for every custom home.

Other agents retain their existing behavior. Their native profile adapters need to
relocate their hooks/MCP configuration as well as credentials before being offered.

Verification:

```sh
node --test tests/agent-account-profiles.test.mjs tests/account-profile-limits.test.mjs tests/agent-account-profile-settings.test.mjs tests/agent-launch-dialog.test.mjs tests/duo-account-profiles.test.mjs tests/account-profile-regressions.test.mjs
npm run build
node scripts/smoke-agent-account-profiles.mjs
```

The Electron smoke uses two synthetic native CLI accounts through the real
LimitsService, then exercises the built renderer's usage rows, profile creation,
account picker, same-ID home-switch invalidation and session badge. All settings and screenshots stay in its printed
temporary evidence directory; it performs no real provider requests.
