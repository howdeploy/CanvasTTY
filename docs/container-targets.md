# OpenShell and Podman targets

## Launch by sandbox name

The host can authorize one OpenShell workspace for agent discovery with `agent-openshell.json` in the CanvasTTY user data directory. This is a workspace-wide grant for its provider, including future sandboxes. It is independent of permission to launch individual saved profiles. Changes take effect on the next app start.

```json
{
  "gateway": "local",
  "workspace": "studio",
  "provider": "pi",
  "cwd": "/srv/projects/studio",
  "workdir": "/sandbox/projects"
}
```

Optional `runtimeDir`, `agentHome`, `piProvider` and `model` use the same format as saved targets. Only configure `startup` with an absolute path to a trusted host executable that handles `--gateway-only`. It may run at launch or restore. Never accept this path from an agent or a sandbox.

`providers` and `list_providers` show live names and states in `openShell.sandboxes`. They never start a gateway. Use `open --sandbox NAME` for a visible card, `create --sandbox NAME` for a controlled worker or `spawn_agent({"sandbox":"NAME"})` from an orchestrator. Each uses normal mode. Without a local CLI, an agent request for the workspace provider with no explicit mode or target can also select the sandbox automatically. A named sandbox never falls back to the host. A saved `target` still requires its own permission.

Automatic selection (`sandbox: "auto"`) uses a matching project, a sole ready sandbox, the gateway-provider name, then a sole eligible sandbox. Ambiguous choices return their names. The local project must stay inside the authorized root. The sandbox starts in the workspace's remote working directory. Credentials, runtime paths and startup commands stay on the host.

## Saved targets

A profile (also called a target) connects a project on your personal canvas to an existing OpenShell sandbox or Podman container. Profiles live in your local settings. A new installation has no profiles.

## Set up a target

1. Make the selected client (`openshell` or `podman`) available on the host. Install and configure the agent inside the environment. The local project directory and the directory in the environment must already exist. Set up any mounts separately.
2. Click **OpenShell** on Home or right-click the canvas and choose **OpenShell · Podman → + Profile**. For a sandbox managed by an OpenShell gateway, including one backed by Podman, select **OpenShell**. Choose **Podman** for a standalone container.
3. If applicable, pick your runtime folder. Choose a gateway and workspace for OpenShell, then a sandbox or container. The list includes stopped containers. Listing runs no startup program and launches no agent. Use **Refresh list** to reload it. If the service is offline, you can enter names manually.
4. Choose **Agent** or **Terminal**. The agent list shows programs CanvasTTY supports. Check that the selected program is installed inside the container. Review the suggested ID, local project folder, and working directory inside the container.
5. Click **Save and launch**. Every saved profile gets a launch button in **OpenShell**. Each click creates a new card. Use the pencil to edit a profile. **Settings → Agents → OpenShell · Podman** also manages profiles. You can import the examples below with **Paste JSON** after replacing the sample values.

## Continue an existing conversation

1. In **OpenShell**, click **Continue conversation** next to the saved profile and enter the agent's full **Conversation ID**. You can also open the provider from Home and choose the profile under **Where**. A matching stopped card can be linked under **Card**. The card retains its name, size and position.
2. If an earlier Pi is still running, choose **Open a copy of the conversation** before launching. Pi forks the saved history into a new card with a separate ID. Changes in the two conversations stay separate. To continue the original ID, first make sure no other process is writing to it.
3. Choose **Agent sessions after restart → Continue conversations**. Leave the card open when quitting CanvasTTY. **Reopen windows** starts fresh conversations. Closing a card removes it from the canvas and leaves the sandbox and its storage in place.

## Example profiles

### Pi in OpenShell

```json
{
  "id": "studio-pi",
  "engine": "openshell",
  "provider": "pi",
  "gateway": "local",
  "workspace": "default",
  "name": "studio",
  "cwd": "/srv/projects/studio",
  "workdir": "/sandbox/projects/studio",
  "agentHome": "/sandbox/agent_home"
}
```

Set `agentHome` only if you need to set `HOME` and source that user's `.bashrc` in the container. This requires Bash there. Pi also accepts `piProvider` and `model` for the CLI's provider and model flags. Keep credentials inside the environment.

### Standalone Podman

```json
{
  "id": "studio-shell",
  "engine": "podman",
  "provider": "terminal",
  "name": "studio",
  "cwd": "/srv/projects/studio",
  "workdir": "/work"
}
```

For a dedicated runtime directory, `runtimeDir` selects `config/`, `state/` and `data/` under that directory. OpenShell uses `tls/` there. Podman uses `tmp/` and `podman/{storage,run,tmp,networks}`. Leave this field blank to use the normal client configuration.

## Restore and access

- CanvasTTY checks the target before each launch and starts it if stopped. A saved card remembers the instance ID. If the route changes or the instance is replaced, the card reports an error. Restore the original environment and choose Continue, or create a card for the replacement. CanvasTTY never provisions, replaces or deletes a container.
- For an offline gateway, you can explicitly select a trusted host startup executable in the target editor. CanvasTTY can run it without arguments during launch and restore. Leave it blank if you manage services separately. Clipboard import clears this field and the permission to launch through another agent.
- The launch opens a new terminal process in the saved environment. It cannot attach to an arbitrary process started in a separate SSH terminal. Pi needs a version that supports `--session-id` and `--session`. Opening a copy also requires `--fork`. Each new card gets its own project session ID. With lifecycle hooks enabled and a writable `/tmp`, an extension inside the container reports the active ID and status when you switch conversations, including `/new`, `/resume` and `/fork`. Without these signals CanvasTTY retains the launch ID.
- For other agents, an explicit ID uses the provider's resume command. Without an ID, the usual picker or project continuation rules apply. When multiple cards would select the same latest conversation, they start fresh.
- Targets use the normal profile and the environment's own permissions. Host launch plugins, host protection hooks, the desktop control socket and captured final answers are unavailable inside the container. Choose **Allow agents to launch this target** only for environments you intend to delegate. Controllers can see approved target IDs in `providers` or `list_providers`. Local installation and sign-in information describe the host.

To start a new worker via the [control CLI](agent-orchestration.md), run the following command in the CanvasTTY repository with agent control enabled.

```sh
node scripts/canvastty-control.mjs create --target studio-pi
```

The equivalent `spawn_agent` arguments are `{"target":"studio-pi"}`. CanvasTTY looks up the agent and host project folder locally. Explicit provider and folder values must match the saved profile. Existing project and delegation limits still apply. The agent cannot create or edit profiles through either of these commands.
