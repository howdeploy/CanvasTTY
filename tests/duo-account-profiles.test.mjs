import assert from 'node:assert/strict';
import test from 'node:test';
import { mkdtemp, rm } from 'node:fs/promises';
import { join } from 'node:path';
import { tmpdir } from 'node:os';
import { CanvasDuoService, parseDuoInvite } from '../src/main/services/CanvasDuoService.ts';
import { TerminalManager } from '../src/main/services/TerminalManager.ts';
import { TerminalSessionStore } from '../src/main/services/TerminalSessionStore.ts';
import { duoWorkspace, duoTerminalTransport } from '../src/renderer/src/features/duo/duoWorkspaceRuntime.ts';
import { SettingsStore } from '../src/main/services/SettingsStore.ts';
import { pickDuoSettings } from '../src/shared/duoDocument.ts';
import { selectHomeModel } from '../src/renderer/src/features/home/homeModel.ts';
import { availableRegistry, fakeSpawner } from './helpers/terminal.mjs';

const loopback = code => {
  const invite = parseDuoInvite(code); invite.host = '127.0.0.1';
  return 'canvasduo://' + Buffer.from(JSON.stringify(invite)).toString('base64url');
};
async function fixture(t, { fullCanvas = false, documentSync = false, sharedFolders, support = true } = {}) {
  const root = await mkdtemp(join(tmpdir(), 'duo-accounts-'));
  const calls = [];
  const a = { id: 'a', name: 'Host A', provider: 'codex', homePath: join(root, 'a'), launcherEnabled: true, limitsEnabled: true };
  const b = { ...a, id: 'b', name: 'Host B', homePath: join(root, 'b') };
  const state = { profiles: [a, b], cli: 'codex-cli-v1', quotaReads: 0 };
  const manager = new TerminalManager(() => {}, availableRegistry(), undefined, undefined, true, fakeSpawner(calls));
  manager.configureAccountProfiles(() => state.profiles);
  manager.configureSessionPersistence(new TerminalSessionStore(root), 'continue');
  await manager.restorePersistedSessions();
  const document = { snapshot: async () => ({ settings: pickDuoSettings(new SettingsStore(root, 'en', 'linux').get()), materials: { items: [] }, plugins: [], browser: {} }),
    edit: async () => {}, resource: async () => {}, clear() {}, setSharedFolders() {}, isPathAllowed: path => path === root ? path : null };
  const surface = { capture: async () => ({ id: 'frame', at: Date.now(), viewport: { x: 0, y: 44, width: 900, height: 600 }, image: 'data:image/jpeg;base64,AA', layers: [] }), input: async () => {}, release() {} };
  const host = new CanvasDuoService(manager, { cwd: root, document, surface, ...(support ? {
    accountProfiles: () => state.profiles,
    accountCliIdentity: profile => profile.binaryPath ?? state.cli,
    accountLimits: () => { state.quotaReads++; return { providers: ['codex'], snapshot: { fetchedAt: 1, providers: [
      { provider: 'codex', accountProfileId: 'a', accountProfileName: 'Host A', state: 'available', source: 'codex-app-server', fetchedAt: 1, accountScope: 'private-scope', windows: [] },
      { provider: 'codex', accountProfileId: 'b', state: 'unavailable', source: 'codex-app-server', checkedAt: 1, reason: 'not-authenticated' }
    ] } }; }
  } : {}) });
  let guestCreates = 0;
  const guest = new CanvasDuoService({ listMetadata: () => [], create() { guestCreates++; throw Error('guest PTY'); }, readBuffer() {}, geometry() {}, inputChecked: () => false });
  t.after(async () => { await Promise.all([host.stop(), guest.stop()]); await manager.shutdown(); await rm(root, { recursive: true, force: true }); });
  const started = await host.command({ action: 'host', transport: 'lan', selected: [], controlled: [], manage: true, fullCanvas, documentSync, ...(sharedFolders ? { sharedFolders: [root] } : {}) });
  const joined = await guest.command({ action: 'join', invite: loopback(started.state.invites[0]) });
  const selection = (catalog, id = 'a') => ({ accountProfileId: id, accountProfileRevision: catalog.profiles.find(p => p.id === id)?.revision });
  const request = extra => ({ action: 'create', provider: 'codex', profile: 'normal', x: 1, y: 1, ...extra });
  return { root, state, host, guest, manager, calls, joined, selection, request, guestCreates: () => guestCreates };
}

for (const mode of [{}, { sharedFolders: true }, { fullCanvas: true }, { fullCanvas: true, documentSync: true, sharedFolders: true }]) {
  test(`Duo host and managing guest launch A/B on the host in ${JSON.stringify(mode)}`, async t => {
    const f = await fixture(t, mode);
    const catalog = f.joined.state.accounts;
    for (const [service, id] of [[f.host, 'a'], [f.guest, 'b']]) {
      const created = await service.command(f.request(f.selection(catalog, id)));
      assert.equal(f.calls.at(-1).options.env.CODEX_HOME, join(f.root, id));
      const card = created.snapshot.cards.find(card => card.id === created.snapshot.createdId);
      assert.deepEqual(card.accountProfile, { id, name: `Host ${id.toUpperCase()}`, provider: 'codex' });
      assert.equal(card.accountProfile.homePath, undefined);
      const saved = f.manager.getMetadata(card.id);
      assert.equal(saved.accountProfile.homePath, join(f.root, id));
      f.calls.at(-1).process.emitExit(0);
      f.manager.restart(card.id);
      assert.equal(f.calls.at(-1).options.env.CODEX_HOME, join(f.root, id));
    }
    assert.equal(f.guestCreates(), 0);
    const wire = JSON.stringify(await f.guest.command({ action: 'snapshot' }));
    for (const privateValue of [join(f.root, 'a'), join(f.root, 'b'), 'codex-cli-v1', 'private-scope', 'homePath', 'binaryPath', 'accountScope']) assert.equal(wire.includes(privateValue), false, privateValue);
    const rows = selectHomeModel([], catalog.limits, 'ready', Date.now(), catalog.limitProviders, catalog.profiles).limitRows;
    assert.deepEqual(rows.map(row => row.accountProfileId), ['a', 'b']);
  });
}

test('stale/forged/wrong-provider/disabled profiles are refused before any PTY; name and Usage edits keep selection valid', async t => {
  const f = await fixture(t);
  const initial = f.selection(f.joined.state.accounts);
  f.state.profiles[0] = { ...f.state.profiles[0], name: 'Renamed', limitsEnabled: false };
  let catalog = (await f.host.command({ action: 'state' })).state.accounts;
  assert.equal(catalog.profiles[0].revision, initial.accountProfileRevision);
  assert.deepEqual(catalog.limits.providers.map(row => row.accountProfileId), ['b']);
  await f.guest.command(f.request(initial));
  f.state.profiles[0] = { ...f.state.profiles[0], homePath: join(f.root, 'changed') };
  let count = f.calls.length;
  await assert.rejects(f.guest.command(f.request(initial)), /changed/);
  assert.equal(f.calls.length, count);
  catalog = (await f.host.command({ action: 'state' })).state.accounts;
  const changedHome = f.selection(catalog);
  await f.host.command(f.request(changedHome));
  assert.equal(f.calls.at(-1).options.env.CODEX_HOME, join(f.root, 'changed'));
  // Executable, availability and removal/disablement invalidate the same id too.
  for (const edit of [
    () => { f.state.cli = 'other-cli'; },
    () => { f.state.cli = null; },
    () => { f.state.profiles[0].launcherEnabled = false; },
    () => { f.state.profiles = f.state.profiles.slice(1); }
  ]) {
    edit(); count = f.calls.length;
    await assert.rejects(f.host.command(f.request(changedHome)), /changed/);
    assert.equal(f.calls.length, count);
  }
  const b = f.selection((await f.host.command({ action: 'state' })).state.accounts, 'b');
  for (const extra of [{ ...b, accountProfileRevision: 'forged' }, { ...b, accountProfileRevision: undefined }, { ...b, provider: 'claude' }, { accountProfileId: 'guest-local' }]) {
    count = f.calls.length;
    await assert.rejects(f.guest.command(f.request(extra)), /changed/);
    assert.equal(f.calls.length, count);
  }
});

test('management permission is enforced and revision tokens cannot cross workspaces', async t => {
  const f = await fixture(t);
  const selection = f.selection(f.joined.state.accounts);
  await f.host.command({ action: 'select', selected: [], controlled: [], manage: false });
  await assert.rejects(f.guest.command(f.request(selection)), /not granted/);
  assert.equal(f.calls.length, 0);
  await f.host.command({ action: 'host', transport: 'lan', selected: [], controlled: [], manage: true });
  await assert.rejects(f.host.command(f.request(selection)), /changed/);
  assert.equal(f.calls.length, 0);
});

test('full-canvas guests use validated host accounts and never fall back to a local launch', async t => {
  const f = await fixture(t, { fullCanvas: true });
  const oldWindow = globalThis.window;
  t.after(() => { globalThis.window = oldWindow; duoWorkspace.publish({ state: { role: 'idle' } }); });
  globalThis.window = { canvasTTY: { duo: { command: command => f.guest.command(command) } } };
  duoWorkspace.publish(f.joined);
  let local = 0;
  const transport = duoTerminalTransport({ create: async () => { local++; return { id: 'default' }; } });
  const selection = f.selection(duoWorkspace.get().reply.state.accounts, 'b');
  const card = await transport.create({ provider: 'codex', profile: 'normal', position: { x: 0, y: 0 }, ...selection });
  assert.equal(local, 0);
  assert.equal(card.accountProfileBadge.id, 'b');
  assert.equal(card.accountProfile, undefined);
  await transport.create({ provider: 'codex', profile: 'normal', position: { x: 0, y: 0 } });
  assert.equal(local, 0, 'default guest launches also stay on the host');
  assert.equal(f.calls.length, 2);
  const previous = duoWorkspace.get().reply;
  duoWorkspace.publish({ ...previous, state: { ...previous.state, accounts: undefined } });
  await assert.rejects(transport.create({ provider: 'codex', profile: 'normal', position: { x: 0, y: 0 }, ...selection }), /does not support/);
  assert.equal(local, 0);
  assert.equal(f.calls.length, 2, 'no default account fallback on the host');
});

test('a host without account capability explicitly rejects named requests', async t => {
  const f = await fixture(t, { support: false });
  assert.equal(f.joined.state.accounts, undefined);
  await assert.rejects(f.guest.command(f.request({ accountProfileId: 'a', accountProfileRevision: 'x' })), /unsupported/);
  assert.equal(f.calls.length, 0);
});

test("full-canvas host plugin options reach the manager for both default and named accounts", async t => {
  const f = await fixture(t, { fullCanvas: true });
  const seen = [];
  f.manager.configureLaunchPipeline({ normalizeOptions: (_provider, options) => { seen.push(options); return undefined; }, unavailable: () => [],
    prepare: async () => ({ ok: true, env: {}, args: [], secrets: {}, envSources: {}, cleanup: async () => {} }), forgetSession: async () => {} });
  const oldWindow = globalThis.window;
  t.after(() => { globalThis.window = oldWindow; duoWorkspace.publish({ state: { role: 'idle' } }); });
  globalThis.window = { canvasTTY: { duo: { command: command => f.host.command(command) } } };
  duoWorkspace.publish(await f.host.command({ action: 'snapshot' }));
  const local = [];
  const transport = duoTerminalTransport({ create: async request => {
    local.push(request);
    return f.manager.create(request);
  } });
  const options = { 'fixture.tools': { extraTool: true } };
  const request = { provider: 'codex', profile: 'normal', cwd: f.root, position: { x: 0, y: 0 }, launchOptions: options };
  await transport.create(request);
  const named = { ...request, ...f.selection(duoWorkspace.get().reply.state.accounts) };
  await transport.create(named);
  assert.deepEqual(local, [request, named], "full-canvas hosts pass both launches to local IPC with the account revision intact");
  assert.deepEqual(seen, [options, options]);
  const count = f.calls.length;
  await assert.rejects(f.guest.command(f.request({ ...f.selection(f.joined.state.accounts), launchOptions: options })), /selected by the host/);
  assert.equal(f.calls.length, count);
});
