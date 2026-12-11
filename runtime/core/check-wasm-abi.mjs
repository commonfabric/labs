/** Exercises the same binary request and refusal through the browser export and native CLI. */

// deno-lint-ignore-file no-external-import

import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { readFile } from "node:fs/promises";

const [native, wasm, flowCli] = process.argv.slice(2);
assert(
  native && wasm,
  "Pass the paths to the native CLI and WebAssembly module",
);
const { instance } = await WebAssembly.instantiate(await readFile(wasm));
const { alloc, install, evaluate, evaluate_prepared, dealloc, memory } =
  instance.exports;
const encoder = new TextEncoder();

function exchange(method, body) {
  const bytes = encoder.encode(body);
  const pointer = alloc(bytes.length);
  assert.notEqual(pointer, 0);
  assert.equal(alloc(bytes.length), 0, "one request buffer per instance");
  new Uint8Array(memory.buffer, pointer, bytes.length).set(bytes);
  assert.equal(method(pointer, bytes.length + 1), 0n);
  const packed = method(pointer, bytes.length);
  assert.notEqual(packed, 0n);
  const start = Number(BigInt.asUintN(32, packed >> 32n));
  const length = Number(packed & 0xffff_ffffn);
  const result = new TextDecoder().decode(
    new Uint8Array(memory.buffer, start, length),
  );
  dealloc(start, length);
  return result;
}

function roundTrip(body) {
  const result = exchange(evaluate, body);
  const cli = spawnSync(native, { input: body + "\n", encoding: "utf8" });
  assert.equal(cli.status, 0, cli.stderr);
  assert.equal(result, cli.stdout.trimEnd());
  return JSON.parse(result);
}

const request = {
  op: "event",
  event: "save",
  actor: { id: "ada", role: "writer" },
  snapshot: {},
  plan: {
    tables: {
      notes: { fields: { title: "string" }, write: "self", read: "self" },
    },
    events: {
      save: [{
        op: "put",
        table: "notes",
        key: { $: "actor" },
        fields: { title: "hello" },
      }],
    },
    view: { $: "rows", table: "notes" },
  },
};

assert.deepEqual(roundTrip(JSON.stringify(request)).view, [
  { $key: "ada", title: "hello" },
]);
const { plan, ...turn } = request;
const runPrepared = (turn) =>
  JSON.parse(exchange(evaluate_prepared, JSON.stringify(turn)));
assert.equal(runPrepared(turn).error.code, "invalid_plan");
assert.deepEqual(JSON.parse(exchange(install, JSON.stringify(plan))), {
  ok: true,
  allRowsVisible: false,
});
assert.deepEqual(runPrepared(turn), roundTrip(JSON.stringify(request)));
request.actor.role = "reader";
assert.equal(roundTrip(JSON.stringify(request)).error.code, "refused");
assert.equal(runPrepared(turn).error.code, "refused");
request.plan.view.table = "missing";
assert.equal(roundTrip(JSON.stringify(request)).error.code, "invalid_plan");
assert.equal(JSON.parse(exchange(install, JSON.stringify(plan))).ok, false);
assert.equal(runPrepared(turn).error.code, "invalid_plan");
assert.equal(roundTrip("{broken json").error.code, "invalid_request");

const actor = { $: "actor" };
const arg = (name) => ({ $: "arg", name });
const generatedPlan = {
  tables: {
    notes: {
      fields: { issuer: "string", score: "integer", title: "string" },
      write: "issuer",
      read: "issuer",
    },
  },
  events: {
    save: [{
      op: "put",
      table: "notes",
      key: { $: "key", parts: [actor, arg("slot")] },
      fields: {
        score: { $: "add", left: arg("score"), right: 1 },
        title: { $: "trim", value: arg("title") },
      },
    }, {
      op: "require",
      test: { $: "not", value: { $: "not", value: arg("allow") } },
    }],
    remove: [{ op: "delete", table: "notes", key: arg("key") }],
  },
  view: {
    notes: {
      $: "rows",
      table: "notes",
      sort: [{ field: "score", desc: true }],
      project: ["$key", "title", "score"],
    },
  },
};

assert.equal(
  JSON.parse(exchange(install, JSON.stringify(generatedPlan))).ok,
  true,
);
const authors = ["ada", "zoë🙂", "__proto__"];
const scores = [0, -7, Number.MIN_SAFE_INTEGER, Number.MAX_SAFE_INTEGER - 1];
const titles = ["café", "\u0000escaped", "\u0085trimmed\u0009", "日本語 🧵"];
const tape = [];
const observations = [];
const state = { notes: Object.create(null) };

function record(turn) {
  const call = { ...turn, snapshot: state };
  tape.push(JSON.stringify({ ...call, plan: generatedPlan }));
  const bytes = exchange(evaluate_prepared, JSON.stringify(call));
  observations.push(bytes);
  const observation = JSON.parse(bytes);
  for (const patch of observation.patches ?? []) {
    if (patch.row === null) delete state[patch.table][patch.key];
    else state[patch.table][patch.key] = patch.row;
  }
  return observation;
}

for (let index = 0; index < 36; index++) {
  const id = authors[index % authors.length];
  const slot = index % 5;
  const score = scores[index % scores.length];
  const title = titles[index % titles.length];
  const allow = index % 4 !== 0;
  const writer = { id, role: "writer" };
  const ownerKey = JSON.stringify([id, slot]);
  const other = authors[(index + 1) % authors.length];
  const result = record({
    op: "event",
    event: "save",
    actor: writer,
    args: { slot, score, title, allow },
  });
  assert.equal(result.ok, allow);
  if (!allow) {
    assert.equal(result.error.code, "refused");
    assert.equal(result.patches, undefined);
  } else {
    assert(
      result.view.notes.some((row) =>
        row.$key === ownerKey && row.score === score + 1
      ),
    );
  }
  const read = record({ op: "read", actor: { id: other, role: "reader" } });
  assert(
    Object.values(read.snapshot.notes).every((row) => row.issuer === other),
  );
  assert(!read.view.notes.some((row) => row.$key === ownerKey));
  if (allow && index % 3 === 1) {
    const crossOwner = record({
      op: "event",
      event: "remove",
      actor: { id: other, role: "writer" },
      args: { key: ownerKey },
    });
    assert.equal(crossOwner.error.code, "refused");
    assert.equal(crossOwner.patches, undefined);
    const removed = record({
      op: "event",
      event: "remove",
      actor: writer,
      args: { key: ownerKey },
    });
    assert.deepEqual(removed.patches, [{
      table: "notes",
      key: ownerKey,
      row: null,
    }]);
  }
}
const overflow = record({
  op: "event",
  event: "save",
  actor: { id: authors[0], role: "writer" },
  args: { slot: 12, score: Number.MAX_SAFE_INTEGER, title: "", allow: true },
});
assert.equal(overflow.error.code, "invalid_value");
assert.equal(overflow.patches, undefined);

const replay = spawnSync(native, { input: tape.join("\n") + "\n" });
assert.equal(replay.status, 0, replay.stderr.toString());
assert.deepEqual(replay.stdout, Buffer.from(observations.join("\n") + "\n"));
console.log(
  `Replayed ${tape.length} prepared WebAssembly calls through the native CLI byte for byte.`,
);

// Write raw decimal zero tokens so JavaScript's JSON encoder cannot erase
// the sign before either runtime receives the request.
for (
  const [prior, next] of [["-0.0", "0.0"], ["0.0", "-0.0"], ["-0.0", "-0.0"]]
) {
  const body = JSON.stringify({
    op: "event",
    event: "save",
    actor: { id: "writer", role: "writer" },
    snapshot: { samples: { existing: { data: [{ n: "prior-sign" }] } } },
    args: { data: [{ n: "next-sign" }] },
    plan: {
      tables: { samples: { write: "writer", fields: { data: "json" } } },
      events: {
        save: [{
          op: "put",
          table: "samples",
          key: "existing",
          fields: { data: { $: "arg", name: "data" } },
        }],
      },
      view: { sameNumber: { $: "eq", left: "prior-sign", right: "next-sign" } },
    },
  }).replaceAll('"prior-sign"', prior).replaceAll('"next-sign"', next);
  const observation = roundTrip(body);
  assert.equal(observation.view.sameNumber, true);
  if (Object.is(Number(prior), Number(next))) {
    assert.deepEqual(observation.patches, []);
  } else {
    assert(Object.is(observation.patches[0].row.data[0].n, Number(next)));
  }
}
console.log(
  "Signed zero changes and no-ops match the native and WebAssembly ABI.",
);

if (flowCli) {
  const { check_flows } = instance.exports;
  const existingPlanRead = JSON.stringify({
    op: "read",
    actor: { id: "ada", role: "reader" },
    snapshot: {},
  });
  const before = exchange(evaluate_prepared, existingPlanRead);
  assert.equal(JSON.parse(before).ok, true);

  const declared = (policy) => ({ kind: "declared", policy });
  const dynamic = { kind: "dynamic" };
  const pair = (source, destination) => ({ source, destination });
  const confidentiality = (clauses) => ({
    kind: "confidentiality_only",
    confidentiality: clauses,
  });
  const expectFlow = (body, expected) => {
    const wasmReply = exchange(check_flows, body);
    const cli = spawnSync(flowCli, { input: body + "\n", encoding: "utf8" });
    assert.equal(cli.status, 0, cli.stderr);
    assert.equal(cli.stdout, wasmReply + "\n");
    assert.deepEqual(JSON.parse(wasmReply), expected);
  };
  const refuse = (body, code) =>
    expectFlow(body, { ok: false, error: { code } });
  const privateAtom = { user: "did:key:alice" };
  const publicLabel = confidentiality([]);
  const alice = confidentiality([[privateAtom]]);
  const policies = [
    publicLabel,
    alice,
    { kind: "runtime" },
    confidentiality([[{ expires: 30 }]]),
  ];
  const pairs = [
    pair([declared(0), declared(1)], [declared(0)]),
    pair([declared(0), declared(1)], [declared(1)]),
    pair([{ kind: "existence", relation: 7 }], [declared(1)]),
    pair([], [declared(0)]),
    pair([declared(1)], [declared(2)]),
    pair([declared(3)], [declared(1)]),
  ];
  const call = { version: 1, policies, pairs };
  const valid = JSON.stringify(call);
  expectFlow(valid, {
    ok: true,
    verdicts: [
      "refused",
      "allowed",
      "not_static",
      "allowed",
      "not_static",
      "not_static",
    ],
  });

  refuse(" " + valid, "non_canonical");
  refuse(JSON.stringify({ pairs, version: 1, policies }), "non_canonical");
  refuse(
    valid.replace("did:key:alice", "did:key:\\u0061lice"),
    "non_canonical",
  );
  refuse(valid.replace('"version":1', '"version":2'), "unsupported_version");
  refuse(
    valid.replace('"version":1', '"version":1,"version":1'),
    "invalid_request",
  );
  refuse(
    JSON.stringify({ ...call, suppliedViewer: "alice" }),
    "invalid_request",
  );
  refuse(
    JSON.stringify({ ...call, pairs: [pair([dynamic, declared(23)], [])] }),
    "unknown_policy",
  );
  refuse(
    JSON.stringify({
      ...call,
      pairs: [pair([{ kind: "fictitious_grant" }], [])],
    }),
    "invalid_request",
  );
  refuse(
    JSON.stringify({ ...call, pairs: [pair(Array(17).fill(declared(0)), [])] }),
    "request_too_large",
  );
  const heavy = confidentiality(Array(8).fill(Array(8).fill(privateAtom)));
  const repeated = Array(3).fill(declared(0));
  refuse(
    JSON.stringify({
      version: 1,
      policies: [heavy],
      pairs: Array(5).fill(pair(repeated, repeated)),
    }),
    "request_too_large",
  );
  refuse(" ".repeat(64 * 1024 + 1), "request_too_large");
  refuse(
    JSON.stringify({ ...call, policies: [{ kind: "runtime", floor: [] }] }),
    "invalid_request",
  );
  assert.equal(exchange(evaluate_prepared, existingPlanRead), before);

  console.log(
    "Canonical flow verdicts and decoder errors match across native and WebAssembly.",
  );
}
