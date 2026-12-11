// deno-lint-ignore-file no-external-import
import assert from "node:assert/strict";
import { parity } from "./parity.mjs";

const chunks = [];
for await (const chunk of process.stdin) chunks.push(chunk);
const { plan } = JSON.parse(Buffer.concat(chunks).toString());
const { exact, close } = await parity(...process.argv.slice(2));
const initial = {
  b: { number: 701, title: "Later" },
  a: { number: 701, title: "First" },
};
const rows = (orders) =>
  Object.keys(orders).sort().map(($key) => ({ $key, ...orders[$key] }));

const criteria = ({ number, title }) => ({ number, title });

const request = (event, args, options = {}) => ({
  op: "event",
  plan,
  actor: { id: "writer", role: "writer" },
  id: "event",
  snapshot: { orders: initial },
  event,
  args,
  ...options,
});

try {
  const first = rows(initial).find((row) => row.number === 701);
  assert.equal(first.title, "First");
  const found = await exact(request("check", criteria(first)));
  assert.equal(found.result.ok, true);
  const missing = await exact(request("check", { number: 700, title: "" }));
  assert.equal(missing.result.error.message, "Event precondition failed");

  const removed = structuredClone(initial);
  delete removed[first.$key];
  const afterRemoval = rows(removed).find((row) => row.number === 701);
  const deletion = await exact(request("removeFirst", {
    id: first.$key,
    number: 701,
    priorTitle: first.title,
    nextTitle: afterRemoval.title,
  }));
  assert.equal(deletion.result.ok, true);
  assert.deepEqual(deletion.result.view.orders, rows(removed));

  const renumbered = structuredClone(initial);
  renumbered[first.$key].number = 702;
  const afterRenumber = rows(renumbered).find((row) => row.number === 701);
  const update = await exact(request("renumberFirst", {
    id: first.$key,
    number: 701,
    nextNumber: 702,
    priorTitle: first.title,
    nextTitle: afterRenumber.title,
  }));
  assert.equal(update.result.ok, true);
  assert.deepEqual(update.result.view.orders, rows(renumbered));

  const scopedPlan = structuredClone(plan);
  scopedPlan.tables.orders.read = "self";
  scopedPlan.tables.orders.write = "self";
  delete scopedPlan.viewInputs;
  const scoped = await exact(request("check", criteria(afterRemoval), {
    plan: scopedPlan,
    actor: { id: "b", role: "writer" },
  }));
  assert.equal(scoped.result.ok, true);
  const denied = await exact(request("check", criteria(first), {
    plan: scopedPlan,
    actor: { id: "b", role: "writer" },
  }));
  assert.equal(denied.result.error.message, "Event precondition failed");
  console.log("Native and Wasm match the ordered JavaScript find oracle");
} finally {
  close();
}
