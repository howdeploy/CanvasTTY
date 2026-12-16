# OpenShell and Podman targets

A target connects a project on your personal canvas to an existing OpenShell sandbox or Podman container. For an OpenShell gateway backed by Podman, choose **OpenShell · Podman**. The gateway manages the container. Choose **Podman** for a standalone container.

## Set up a target

1. Make the selected client (`openshell` or `podman`) available on the host. Install and configure the agent inside the environment. The local project directory and the directory in the environment must already exist. Set up any mounts separately.
2. Open **Settings → Agents → OpenShell · Podman**. Select **+ Target** or copy one object below and choose **Paste JSON**. Replace the sample values and save.
3. Open the provider from Home or the canvas menu. Choose the target under **Where**. Launch with a blank **Conversation ID** for a new conversation, or enter the agent's full session ID to resume one. A matching stopped card can be linked under **Card**. The card retains its name, size and position.
4. If an earlier Pi is still running, choose **Open a copy of the conversation** before launching. Pi forks the saved history into a new card with a separate ID. Changes in the two conversations stay separate. To continue the original ID, first make sure no other process is writing to it.
5. Choose **Agent sessions after restart → Continue conversations**. Leave the card open when quitting CanvasTTY. **Reopen windows** starts fresh conversations. Closing a card removes it from the canvas and leaves the sandbox and its storage in place.

### Pi in OpenShell

```json
{
  "id": "studio-pi",
  "engine": "openshell",
  "provider": "pi",
  "gateway": "local",
  "workspace": "default",
  "name": "studio",
  "cwd": "/home/me/studio",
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
  "cwd": "/home/me/studio",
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
node scripts/canvastty-control.mjs create --provider pi --target studio-pi --profile normal --cwd /home/me/studio
```

The equivalent `spawn_agent` arguments are `{"provider":"pi","target":"studio-pi","cwd":"/home/me/studio"}`. Existing project and delegation limits still apply.
