import test from 'node:test';
import assert from 'node:assert/strict';
import {importWithFakeReact} from './helpers/fake-react.mjs';
import {validSurfaceInputs} from '../src/shared/duoSurface.ts';

const workspace = {state: {manage: true, workspaceId: 'test-room'}};
const component = await importWithFakeReact('src/renderer/src/features/duo/DuoRemoteBrowser.tsx', 'DuoRemoteBrowser', {
  plugins: [{name: 'guest-workspace', setup(builder) {
    builder.onResolve({filter: /duoWorkspaceRuntime$/}, () => ({path: 'guest', namespace: 'test'}));
    builder.onLoad({filter: /.*/, namespace: 'test'}, () => ({contents:
      'const view = {connected: true, reply: ' + JSON.stringify(workspace) + '}; export const duoWorkspace = {get: () => view}; export const useDuoWorkspace = () => view;'
    }));
  }}]
});

test('remote browser delivers long paste in order through valid input requests', {timeout: 4000}, async t => {
  t.after(() => { component.__unmount(); delete globalThis.window; });
  // ASCII, a surrogate pair at the boundary, and JSON-escaped control characters.
  const text = 'a'.repeat(4095) + '😀' + '\u0001'.repeat(40000);
  const bytes = [];
  const completed = Promise.withResolvers();
  globalThis.window = {canvasTTY: {duo: {command: async ({channel, args}) => {
    try {
      assert.equal(channel, 'browser-input');
      assert.equal(args[0], 'tab');
      const events = args[1];
      assert.ok(validSurfaceInputs(events));
      assert.ok(Buffer.byteLength(JSON.stringify(args)) < 48_000);
      for (const event of events) bytes.push(Buffer.from(event.text, 'utf8'));
      if (Buffer.concat(bytes).length >= Buffer.byteLength(text)) completed.resolve();
      return {...workspace, snapshot: {result: {value: true}}};
    } catch (error) { completed.reject(error); throw error; }
  }}}};
  const root = component.__render(component.DuoRemoteBrowser, {tabId:'tab', visible:false, locale:'en'});
  root.props.onPaste({preventDefault(){}, stopPropagation(){}, clipboardData:{getData: () => text}});
  await completed.promise;
  assert.equal(Buffer.concat(bytes).toString('utf8'), text);
});
