import assert from "node:assert/strict";
import test from "node:test";
import {
  fileCardToRootReference,
  isFileRootUsable,
  registerSharedFolderForFileCard
} from "../src/renderer/src/features/files/fileCardRestore.ts";

test("maps a persisted session card to a session root reference", () => {
  assert.deepEqual(
    fileCardToRootReference({ root: { rootType: "session", sessionId: "session-1" }, folderPath: null }),
    { rootType: "session", sessionId: "session-1" }
  );
});

test("maps a folder card to a folder reference and prefers the persisted folder path", () => {
  assert.deepEqual(
    fileCardToRootReference({ root: { rootType: "folder" }, folderPath: "/tmp/canvastty-project" }),
    { rootType: "folder", folderPath: "/tmp/canvastty-project" }
  );
  // Falls back to a path embedded in the root reference when the card field is empty.
  assert.deepEqual(
    fileCardToRootReference({ root: { rootType: "folder", folderPath: "/tmp/notes" }, folderPath: null }),
    { rootType: "folder", folderPath: "/tmp/notes" }
  );
});

test("a folder card that never picked a folder has no restorable root", () => {
  assert.equal(fileCardToRootReference({ root: { rootType: "folder" }, folderPath: null }), null);
  assert.equal(
    fileCardToRootReference({ root: { rootType: "folder", folderPath: null }, folderPath: null }),
    null
  );
});

test("only a non-null, explicitly available descriptor is usable", () => {
  assert.equal(isFileRootUsable(null), false);
  assert.equal(
    isFileRootUsable({ rootId: "r", label: "root", available: false, rootType: "folder" }),
    false
  );
  assert.equal(
    isFileRootUsable({ rootId: "r", label: "root", available: true, rootType: "folder" }),
    true
  );
  assert.equal(
    isFileRootUsable({ rootId: "r", label: "root", available: true, rootType: "session" }),
    true
  );
});

test("initial guest card uses the canonical folder only after host registration", async () => {
  const descriptor = {rootId: "shared-root", rootType: "folder", folderPath: "/shared/canonical", label: "Project", available: true};
  let finish;
  const calls = [];
  const files = {
    registerRoot: async (reference) => {
      calls.push(reference);
      return new Promise(resolve => { finish = resolve; });
    },
    closeRoot: async (id) => assert.fail(`unexpected close: ${id}`)
  };
  const writes = [];
  const opened = registerSharedFolderForFileCard("/shared/selection", files, () => true).then(root => {
    if (root) writes.push({root: {rootType: "folder"}, folderPath: root.folderPath});
  });
  assert.deepEqual(calls, [{rootType: "folder", folderPath: "/shared/selection"}]);
  assert.deepEqual(writes, [], "no placeholder edit reaches the guest settings router");
  finish(descriptor);
  await opened;
  assert.deepEqual(writes, [{root: {rootType: "folder"}, folderPath: "/shared/canonical"}]);
});

test("guest initialization drops unavailable or no-longer-shared registrations", async () => {
  const descriptor = {rootId: "shared-root", rootType: "folder", folderPath: "/shared", label: "Project", available: true};
  const closed = [];
  const files = (root) => ({
    registerRoot: async () => root,
    closeRoot: async (id) => { closed.push(id); }
  });
  assert.equal(await registerSharedFolderForFileCard("/shared", files(null), () => true), null);
  assert.equal(await registerSharedFolderForFileCard("/shared", files({...descriptor, folderPath: null}), () => true), null);
  assert.equal(await registerSharedFolderForFileCard("/shared", files(descriptor), () => false), null);
  assert.deepEqual(closed, ["shared-root", "shared-root"]);
});
