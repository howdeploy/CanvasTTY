# Native agent account profiles

Settings → Agents → Launchers & limits → Account profiles stores named local
accounts for Codex and Claude Code. Each profile has a home directory, an optional
absolute CLI executable path, and independent launcher and usage switches.
No CLIProxy or account-pool integration is included.

1. Sign in with the official CLI using a separate home for each account:
   `CODEX_HOME=/absolute/home codex login` or
   `CLAUDE_CONFIG_DIR=/absolute/config claude auth login`.
   Use the equivalent environment-variable syntax on Windows.
2. Add the directory as an account profile and give it a recognizable name.
3. Open Codex or Claude from the launcher and choose the account profile.
   “CLI default account” preserves the existing launch behavior.
4. Enable Usage for each account whose quota should appear in the built-in Home
   tile. With named profiles configured, the tile shows the enabled named accounts
   instead of a duplicate default row. To include the default account, add its home
   as a named profile too.

CanvasTTY uses `CODEX_HOME` for Codex and `CLAUDE_CONFIG_DIR` (including its
credential-store location) for Claude. It does not import, copy or rotate logins.
For named subscription profiles, inherited provider API keys, OAuth-token overrides
and backend-URL environment variables are excluded from the launched process;
ordinary default-account launches retain the existing environment behavior.
Custom scripts must honor the selected home environment variables. If the existing
provider override is a proxy wrapper, select the official CLI executable explicitly
for a native subscription profile.

A running card stores a snapshot of its profile. Editing or removing the settings
entry affects new launches; restarting/restoring an existing card retains its
original account home. A malformed saved account is not restored onto the default
account. A same-provider subagent inherits its parent's account; agents and plugins
cannot select another account through the person-only profile field. Agent isolation hides other configured account homes, including homes retained by
open cards after a profile is edited or removed. Local profiles
are not handed to remote/container environments. In Duo the host owns the account
catalog: both the host and a guest with workspace management permission can choose
a host profile using the same account picker. HOME paths and executable settings
stay on the host; shared cards carry only the account label. A selection that was
removed, disabled or changed while the picker was open requires explicit reselection
instead of silently using the default account. Older Duo hosts show an unsupported
message for named accounts.
Isolated profiles need separate, non-overlapping account directories; use sibling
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
