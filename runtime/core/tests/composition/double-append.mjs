// deno-lint-ignore-file no-external-import
import assert from "node:assert/strict";
import { parity } from "./parity.mjs";

const chunks = [];
for await (const chunk of process.stdin) chunks.push(chunk);
const [{ plan }, { plan: legacy }] = JSON.parse(
  Buffer.concat(chunks).toString(),
);
const [first, second] = plan.events.sendPair.map(({ allocationSite }) =>
  allocationSite
);
assert.notEqual(first, second);
const wire = {
  op: "event",
  plan,
  snapshot: {},
  actor: { id: "writer", role: "writer" },
  id: "unused-admission-id",
  event: "sendPair",
  args: { first: "First entry", second: "Second entry" },
  allocations: { [first]: "z-opaque", [second]: "a-opaque" },
};
const { exact, close } = await parity(...process.argv.slice(2));

try {
  const inserted = await exact(wire);
  assert.equal(inserted.result.ok, true, JSON.stringify(inserted.result));
  assert.deepEqual(inserted.result.view.messages.map((row) => row.text), [
    "First entry",
    "Second entry",
  ]);
  assert.deepEqual(inserted.result.view.messages.map((row) => row.$key), [
    '["writer","z-opaque"]',
    '["writer","a-opaque"]',
  ]);

  const collision = await exact({
    ...wire,
    allocations: { [first]: "shared", [second]: "shared" },
  });
  assert.equal(collision.result.ok, false);
  assert.match(collision.result.error.message, /already belongs/);
  assert.equal(collision.result.patches, undefined);

  const prior = await exact({ ...wire, snapshot: inserted.result.snapshot });
  assert.equal(prior.result.ok, false);
  assert.equal(prior.result.patches, undefined);
  const missing = await exact({ ...wire, allocations: {} });
  assert.equal(missing.result.ok, false);
  assert.match(missing.result.error.message, /requires a host allocation/);
  const single = await exact({
    ...wire,
    plan: legacy,
    event: "send",
    args: { text: "One entry" },
    id: "legacy-event",
    allocations: {},
  });
  assert.equal(single.result.ok, true);
  assert.deepEqual(single.result.view, { count: 1, sentByViewer: 1 });
  assert.deepEqual(Object.keys(single.result.snapshot.messages), [
    '["writer","legacy-event"]',
  ]);
  console.log("Native and Wasm preserve order and refuse reused identities");
} finally {
  close();
}
