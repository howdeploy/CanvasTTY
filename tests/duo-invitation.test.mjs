import assert from "node:assert/strict";
import test from "node:test";
import { acceptDuoInvitation, takeDuoInvitation } from "../src/main/services/DuoInvitation.ts";
import { DUO_INVITATION_TTL_MS } from "../src/main/services/CanvasDuoService.ts";

test("pending deep links can be collected once and expire when left unopened", (t) => {
  const invite = "canvasduo://" + Buffer.from(JSON.stringify({
    version: 1, host: "127.0.0.1", port: 4321, key: "a".repeat(43)
  })).toString("base64url");
  let now = 100;
  t.mock.method(Date, "now", () => now);
  assert.equal(acceptDuoInvitation(invite), true);
  assert.equal(takeDuoInvitation(), invite);
  assert.equal(takeDuoInvitation(), undefined);
  assert.equal(acceptDuoInvitation(invite), true);
  now += DUO_INVITATION_TTL_MS;
  assert.equal(takeDuoInvitation(), undefined);
});
