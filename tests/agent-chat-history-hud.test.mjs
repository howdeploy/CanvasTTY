import assert from "node:assert/strict";
import test from "node:test";
import { build } from "esbuild";

// Drive the real HUD's state and click handlers without a DOM. Effects perform IPC,
// so the harness supplies the already-loaded history instead.
const react = `
let state, cursor;
export function reset(initial) { state = initial; }
export function render(component, props) { cursor = 0; return component(props); }
export function useState(initial) {
  const i = cursor++;
  if (!(i in state)) state[i] = typeof initial === "function" ? initial() : initial;
  return [state[i], value => { state[i] = typeof value === "function" ? value(state[i]) : value; }];
}
export const useMemo = fn => fn();
export const useCallback = fn => fn;
export const useRef = current => ({ current });
export function useEffect() {}
export const jsx = (type, props) => ({ type, props });
export const jsxs = jsx;
`;
const { outputFiles } = await build({
  stdin: {
    contents: 'export { AgentChatHistoryHud } from "./src/renderer/src/features/workspace/AgentChatHistoryHud.tsx"; export { reset, render } from "react";',
    resolveDir: process.cwd(), loader: "ts"
  },
  jsx: "automatic", bundle: true, platform: "node", format: "esm", write: false, loader: { ".svg": "text", ".png": "text", ".ico": "text" },
  plugins: [{ name: "hud-react", setup(builder) {
    builder.onResolve({ filter: /^react(\/jsx-runtime)?$/ }, () => ({ path: "react", namespace: "hud-react" }));
    builder.onLoad({ filter: /.*/, namespace: "hud-react" }, () => ({ contents: react, loader: "js" }));
  } }]
});
const { AgentChatHistoryHud, reset, render } = await import(`data:text/javascript;base64,${Buffer.from(outputFiles[0].contents).toString("base64")}`);

function find(node, predicate, found = []) {
  if (Array.isArray(node)) { node.forEach(child => find(child, predicate, found)); return found; }
  if (!node || typeof node !== "object") return found;
  if (predicate(node)) found.push(node);
  find(node.props?.children, predicate, found);
  return found;
}
const rows = tree => find(tree, node => node.props?.className?.startsWith("agent-chat-history__item"));

test("collapsing a project preserves only its open conversations and focuses their terminals", () => {
  const now = Date.now();
  // Explicit activity order must not depend on clock ticks while building the fixture.
  const items = ["working", "idle", "exited", "historical"].map((id, index) => ({
    id, provider: "omp", cwd: "/project", title: id, lastActivityAt: now - index
  }));
  const sessions = items.slice(0, 3).map((item, index) => ({
    id: `terminal-${item.id}`, provider: "omp", threadId: item.id, cwd: "/project",
    status: index === 0 ? "working" : "idle", exitCode: index === 2 ? 0 : null
  }));
  // A different agent's identical conversation id must not mark an OMP chat active.
  sessions.push({ ...sessions[0], provider: "codex", threadId: "historical" });
  reset([["omp"], "omp", { omp: { provider: "omp", items } }]);
  let focused;
  const props = { settings: { locale: "en" }, sessions,
    onFocusSession: session => { focused = session; }, onResume: () => assert.fail("an open chat must focus") };
  let tree = render(AgentChatHistoryHud, props);
  assert.equal(rows(tree).length, 4);
  find(tree, node => node.props?.className === "agent-chat-history__project-toggle")[0].props.onClick();
  tree = render(AgentChatHistoryHud, props);
  assert.deepEqual(rows(tree).map(row => row.props.children[0].props.children), ["working", "idle"]);
  rows(tree)[1].props.onClick();
  assert.equal(focused.id, "terminal-idle");
  tree = render(AgentChatHistoryHud, { ...props, sessions: [] });
  assert.equal(rows(tree).length, 0);
  find(tree, node => node.props?.className === "agent-chat-history__project-toggle")[0].props.onClick();
  assert.equal(rows(render(AgentChatHistoryHud, props)).length, 4);
});

const projectToggles = tree => find(tree, node => node.props?.className === "agent-chat-history__project-toggle");
const projectLabels = tree => projectToggles(tree).map(toggle => find(toggle, node => node.type === "strong")[0].props.children);

test("normalizes equivalent project paths, disambiguates duplicate basenames, and ignores trailing dot segments", () => {
  const now = Date.now();
  const items = [
    { id: "a", provider: "codex", cwd: "/work/alpha/app", title: "Alpha", lastActivityAt: now },
    { id: "b", provider: "codex", cwd: "/work/alpha/app/", title: "Alpha trailing", lastActivityAt: now - 1 },
    { id: "c", provider: "codex", cwd: "/work/beta/app", title: "Beta", lastActivityAt: now - 2 },
    { id: "d", provider: "codex", cwd: "C:\\Repos\\Tool\\", title: "Win upper", lastActivityAt: now - 3 },
    { id: "e", provider: "codex", cwd: "c:/repos/tool", title: "Win lower", lastActivityAt: now - 4 },
    { id: "f", provider: "codex", cwd: "/work/demo/.", title: "Trailing dot", lastActivityAt: now - 5 }
  ];
  const sessions = [{ id: "term-a", provider: "codex", cwd: "/work/alpha/app/", status: "idle", exitCode: null }];
  reset([["codex"], "codex", { codex: { provider: "codex", items } }]);
  const tree = render(AgentChatHistoryHud, {
    settings: { locale: "en" }, sessions, onFocusSession: () => {}, onResume: async () => {}
  });
  assert.deepEqual(projectLabels(tree), ["alpha/app", "beta/app", "Tool", "demo"]);
  // Trailing slash on active session cwd still expands the normalized group.
  assert.deepEqual(rows(tree).map(row => row.props.children[0].props.children), ["Alpha", "Alpha trailing"]);
});

test("uses local active session cwd for grouping and ignores plugin environment sessions", () => {
  const now = Date.now();
  const items = [
    { id: "local-chat", provider: "antigravity", cwd: "/work", title: "Local chat", lastActivityAt: now },
    { id: "env-chat", provider: "antigravity", cwd: "/work/local-repo", title: "Local repo chat", lastActivityAt: now - 1 }
  ];
  const sessions = [
    { id: "term-local", provider: "antigravity", threadId: "local-chat", cwd: "/work/subproject", status: "working", exitCode: null },
    {
      id: "term-env", provider: "antigravity", threadId: "env-chat", cwd: "/container/workspace", status: "idle", exitCode: null,
      environment: { pluginId: "env-docker", kind: "container", label: "Docker" }
    }
  ];
  reset([["antigravity"], "antigravity", { antigravity: { provider: "antigravity", items } }]);
  let resumed;
  const tree = render(AgentChatHistoryHud, {
    settings: { locale: "en" }, sessions,
    onFocusSession: () => assert.fail("plugin environment session must not be focused for a local history item"),
    onResume: async item => { resumed = item.id; }
  });
  assert.deepEqual(projectLabels(tree), ["subproject", "local-repo"]);
  // Only the local active project auto-expands; the plugin environment session does not hijack or expand local-repo.
  assert.deepEqual(rows(tree).map(row => row.props.children[0].props.children), ["Local chat"]);
  projectToggles(tree)[1].props.onClick();
  const expanded = render(AgentChatHistoryHud, {
    settings: { locale: "en" }, sessions,
    onFocusSession: () => assert.fail("plugin environment session must not be focused for a local history item"),
    onResume: async item => { resumed = item.id; }
  });
  rows(expanded)[1].props.onClick();
  assert.equal(resumed, "env-chat");
});

test("keeps Windows forward-slash UNC paths distinct from drive-rooted paths using host platform", () => {
  const now = Date.now();
  const previousWindow = globalThis.window;
  globalThis.window = { canvasTTY: { window: { platform: "win32" } } };
  try {
    const items = [
      { id: "unc-slash", provider: "codex", cwd: "//server/share/repo", title: "UNC slash", lastActivityAt: now },
      { id: "unc-backslash", provider: "codex", cwd: "\\\\server\\share\\repo", title: "UNC backslash", lastActivityAt: now - 1 },
      { id: "drive-root", provider: "codex", cwd: "/server/share/repo", title: "Drive root", lastActivityAt: now - 2 }
    ];
    reset([["codex"], "codex", { codex: { provider: "codex", items } }]);
    const tree = render(AgentChatHistoryHud, {
      settings: { locale: "en" }, sessions: [], onFocusSession: () => {}, onResume: async () => {}
    });
    const toggles = projectToggles(tree);
    assert.equal(toggles.length, 2);
    assert.deepEqual(
      toggles.map(toggle => find(toggle, node => node.type === "small")[0].props.children),
      [2, 1]
    );
  } finally {
    if (previousWindow === undefined) delete globalThis.window;
    else globalThis.window = previousWindow;
  }
});

test("preserves literal backslashes in POSIX project basenames when host platform is POSIX", () => {
  const now = Date.now();
  const previousWindow = globalThis.window;
  globalThis.window = { canvasTTY: { window: { platform: "linux" } } };
  try {
    const items = [
      { id: "bs", provider: "codex", cwd: "/work/a\\b", title: "Backslash dir", lastActivityAt: now },
      { id: "nested", provider: "codex", cwd: "/work/a/b", title: "Nested dir", lastActivityAt: now - 1 }
    ];
    reset([["codex"], "codex", { codex: { provider: "codex", items } }]);
    const tree = render(AgentChatHistoryHud, {
      settings: { locale: "en" }, sessions: [], onFocusSession: () => {}, onResume: async () => {}
    });
    assert.deepEqual(projectLabels(tree), ["a\\b", "b"]);
  } finally {
    if (previousWindow === undefined) delete globalThis.window;
    else globalThis.window = previousWindow;
  }
});
