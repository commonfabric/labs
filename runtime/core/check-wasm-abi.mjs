/** Exercises the same binary request and refusal through the browser export and native CLI. */

// deno-lint-ignore-file no-external-import

import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { readFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";

const [native, wasm, flowCli, searchWasm, textWasm, callbackWasm] = process.argv
  .slice(2);
assert(
  native && wasm,
  "Pass the paths to the native CLI and WebAssembly module",
);
const { instance } = await WebAssembly.instantiate(await readFile(wasm));
const { install, evaluate, evaluate_prepared } = instance.exports;
const encoder = new TextEncoder();

function exchange(method, body, core = instance.exports) {
  const { alloc, memory, dealloc } = core;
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
const guarded = structuredClone(request);
guarded.plan.events.save.unshift({ op: "require", test: false });
assert.deepEqual(roundTrip(JSON.stringify(guarded)), {
  ok: false,
  error: { code: "refused", message: "Event precondition failed" },
});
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

const quantified = {
  op: "read",
  actor: { id: "ada", role: "reader" },
  snapshot: {
    checks: {
      '["ada","1"]': { issuer: "ada", done: true },
      '["bea","1"]': { issuer: "bea", done: false },
    },
  },
  plan: {
    tables: {
      checks: {
        fields: { issuer: "string", done: "boolean" },
        write: "issuer",
        read: "issuer",
      },
    },
    events: {},
    view: {
      some: {
        $: "quantify",
        table: "checks",
        field: "done",
        value: true,
        all: false,
        unequal: false,
      },
      every: {
        $: "quantify",
        table: "checks",
        field: "done",
        value: false,
        all: true,
        unequal: true,
      },
    },
  },
};
assert.deepEqual(roundTrip(JSON.stringify(quantified)).view, {
  some: true,
  every: true,
});
quantified.actor.id = "bea";
assert.deepEqual(roundTrip(JSON.stringify(quantified)).view, {
  some: false,
  every: false,
});
quantified.actor.id = "no visible rows";
assert.deepEqual(roundTrip(JSON.stringify(quantified)).view, {
  some: false,
  every: true,
});
quantified.plan.view.some.value = 1;
assert.equal(roundTrip(JSON.stringify(quantified)).error.code, "invalid_plan");

const repo = fileURLToPath(new URL("../../", import.meta.url));
const quantifierSource =
  "base/pattern-compiler/test/fixtures/quantified-inventory";
const compiledQuantifier = spawnSync("deno", [
  "run",
  "--frozen",
  "--no-prompt",
  "--allow-read",
  "--allow-env",
  "base/pattern-compiler/src/cli.ts",
  "--view-inputs",
  quantifierSource + ".tsx",
  quantifierSource + ".lock.json",
], { cwd: repo, encoding: "utf8" });
assert.equal(compiledQuantifier.status, 0, compiledQuantifier.stderr);
const authoredQuantifier = JSON.parse(compiledQuantifier.stdout);
for (const length of [0, 1, 1000]) {
  const instruments = Array.from({ length }, (_, index) => ({
    status: index === 0 ? "available" : "in use",
    reviewed: index < 1,
  }));
  const output = roundTrip(JSON.stringify({
    op: "read",
    plan: authoredQuantifier,
    actor: { id: "ada", role: "reader" },
    snapshot: {
      instruments: Object.fromEntries(
        instruments.map((row, index) => [String(index), row]),
      ),
    },
  }));
  assert.deepEqual(output.view, {
    someAvailable: instruments.some((row) => row.status === "available"),
    allReviewed: instruments.every((row) => row.reviewed !== false),
  });
}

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

if (flowCli) {
  const search = searchWasm
    ? (await WebAssembly.instantiate(await readFile(searchWasm))).instance
      .exports
    : undefined;
  const text = textWasm
    ? (await WebAssembly.instantiate(await readFile(textWasm))).instance.exports
    : undefined;
  const callback = callbackWasm
    ? (await WebAssembly.instantiate(await readFile(callbackWasm))).instance
      .exports
    : text;
  const units = (text) =>
    Array.from({ length: text.length }, (_, index) => text.charCodeAt(index));
  const encode = (value) => {
    if (value === null) return { kind: "null" };
    if (typeof value === "string") {
      return { kind: "utf16", value: units(value) };
    }
    if (typeof value === "boolean") return { kind: "boolean", value };
    if (Array.isArray(value)) {
      return { kind: "array", value: value.map(encode) };
    }
    if (value === undefined || value.kind === "undefined") {
      return { kind: "undefined" };
    }
    if (Object.hasOwn(value, "f64")) return { kind: "f64", value: value.f64 };
    if (Object.hasOwn(value, "utf16")) {
      return { kind: "utf16", value: value.utf16 };
    }
    if (Object.hasOwn(value, "bigint")) {
      return { kind: "int", value: value.bigint };
    }
    return {
      kind: "record",
      value: Object.entries(value).map(([key, entry]) => [
        units(key),
        encode(entry),
      ]),
    };
  };
  const exchangeOperation = (family, operation, input, fuel = 2_000_000) => {
    const body = JSON.stringify({
      version: 1,
      family,
      operation,
      inputs: input.map(encode),
      fuel,
    });
    const core = family === "search"
      ? search
      : family === "text"
      ? text
      : family === "callback"
      ? callback
      : instance.exports;
    const wasmReply = exchange(core.run_operation, body, core);
    const cli = spawnSync(flowCli, ["--operation"], {
      input: body + "\n",
      encoding: "utf8",
    });
    assert.equal(cli.status, 0, cli.stderr);
    assert.equal(cli.stdout, wasmReply + "\n", operation);
    return JSON.parse(wasmReply);
  };
  // Canonical CRSF, with one typed function per module for these fixtures.
  // The vector's descriptive callback name only selects test bytecode.
  const scalarModule = (arity, result, instructions, returnSlot) =>
    Buffer.from([
      67,
      82,
      83,
      70,
      1,
      1,
      arity,
      ...Array(arity).fill(2),
      result,
      arity,
      ...Array(arity).fill(2),
      instructions.length,
      ...instructions.flat(),
      3,
      returnSlot,
    ]).toString("hex");
  const callbacks = new Map([
    [
      "even",
      scalarModule(1, 0, [
        [2, 0, 2, 0x40, 0, 0, 0, 0, 0, 0, 0], // constant Number 2
        [2, 3, 4, 0, 1], // remainder
        [2, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0], // constant Number 0
        [0, 5, 0, 2, 3], // equal
      ], 4),
    ],
    ["times two", scalarModule(1, 2, [[2, 3, 0, 0, 0]], 1)],
    ["sum", scalarModule(2, 2, [[2, 3, 0, 0, 1]], 2)],
    ["ascending numbers", scalarModule(2, 2, [[2, 3, 1, 0, 1]], 2)],
  ]);
  const coveredCallbacks = new Set([
    "find",
    "findIndex",
    "findLast",
    "findLastIndex",
    "some",
    "every",
    "filter",
    "sort",
    "toSorted",
    "map",
    "Array.from",
    "reduce",
    "reduceRight",
  ]);
  const kernelSources = new Map([
    ["for of", "array-for-of.ts"],
    ["forEach", "array-for-each.ts"],
    ["flatMap", "array-flat-map.ts"],
  ]);
  const compileKernel = (file) => {
    const compiler = new URL("../../base/pattern-compiler/", import.meta.url);
    const result = spawnSync("deno", [
      "run",
      "--frozen",
      "--allow-read",
      "--allow-env",

      "./src/cli.ts",
      "--array-kernel",
      "./test/fixtures/" + file,
    ], { cwd: fileURLToPath(compiler), encoding: "utf8" });
    assert.equal(result.status, 0, result.stderr);
    const output = result.stdout.trimEnd();
    assert.equal(JSON.stringify(JSON.parse(output)), output);
    return output;
  };
  const entry = { bigint: "0" };
  const covered = new Set([
    "index",
    "at",
    "includes",
    "indexOf",
    "lastIndexOf",
    "literal",
    "length",
    "entries",
    "keys",
    "values",
    "spread",
    "destructure",
    "reverse",
    "toReversed",
    "pop",
    "shift",
    "slice",
    "splice",
    "toSpliced",
    "with",
    "concat",
    "push",
    "unshift",
    "fill",
    "flat",
    "join",
  ]);
  const counts = {};
  for (
    const family of [
      "array",
      "map",
      "set",
      "record",
      "collection",
      "boolean",
      "json",
      "string",
      "regexp",
      "search",
    ]
  ) {
    const { cases } = JSON.parse(
      await readFile(
        new URL(`./oplib/vectors/${family}.json`, import.meta.url),
        "utf8",
      ),
    );
    counts[family] = 0;
    if (family === "search" && !search) continue;
    if (family === "regexp" && !text) continue;
    for (let { operation, inputs, output } of cases) {
      let destination = family === "regexp" ? "text" : family;
      if (family === "array" && !covered.has(operation)) {
        if (!callback) continue;
        const kernel = kernelSources.get(operation);
        if (kernel) {
          inputs = [inputs[0], compileKernel(kernel)];
          operation = "structured";
        } else {
          if (!coveredCallbacks.has(operation)) continue;
          const [array, name, ...tail] = inputs;
          assert(callbacks.has(name));
          inputs = [array, callbacks.get(name), entry, ...tail];
        }
        destination = "callback";
      }
      if (family === "string") {
        if (operation === "sort") {
          destination = "array";
          operation = "sortText";
          inputs = [inputs];
        } else if (operation === "normalize" && text) {
          destination = "text";
        } else continue;
      }
      if (family === "collection") inputs = ["id", ...inputs];
      if (family === "record") {
        if (operation === "read a") {
          operation = "read";
          inputs = [...inputs, "a"];
        } else if (operation === "destructure") {
          inputs = [...inputs, "a"];
          output = { value: output.a, rest: output.rest };
        }
      }
      const result = exchangeOperation(
        family === "collection" ? "rows" : destination,
        operation,
        inputs,
      );
      if (output && Object.hasOwn(output, "fault")) {
        assert.equal(
          result.error.code,
          output.fault === "RangeError" ? "range_error" : "syntax_error",
          JSON.stringify({ family, operation, result }),
        );
        counts[family]++;
        continue;
      }
      assert.equal(
        result.ok,
        true,
        JSON.stringify({ family, operation, result }),
      );
      assert.deepEqual(result.output, encode(output), `${family} ${operation}`);
      assert(result.fuelUsed > 0);
      counts[family]++;
    }
  }
  assert.deepEqual(counts, {
    array: callback ? 42 : 26,
    map: 6,
    set: 5,
    record: 8,
    collection: 7,
    boolean: 40,
    json: 4,
    string: text ? 8 : 4,
    regexp: text ? 38 : 0,
    search: search ? 22 : 0,
  });
  if (search) {
    assert.equal(
      search.evaluate,
      undefined,
      "the lazy asset has no plan executor",
    );
    const frame = (family, operation, inputs) =>
      JSON.stringify({
        version: 1,
        family,
        operation,
        inputs: inputs.map(encode),
        fuel: 1_000_000,
      });
    const misplaced = JSON.parse(exchange(
      instance.exports.run_operation,
      frame("search", "tokenize", ["words"]),
    ));
    assert.equal(misplaced.error.code, "unknown_operation");
    assert.equal(
      JSON.parse(
        exchange(search.run_operation, frame("array", "length", [[]]), search),
      ).error.code,
      "unknown_operation",
    );
  }
  const nan = { f64: "7ff8000000000000" };
  const minusZero = { f64: "8000000000000000" };
  const plusZero = { f64: "0000000000000000" };
  const reject = (family, operation, input, code, fuel) =>
    assert.equal(
      exchangeOperation(family, operation, input, fuel).error.code,
      code,
    );
  assert.deepEqual(
    exchangeOperation("array", "includes", [[nan], nan]).output,
    encode(true),
  );
  assert.deepEqual(
    exchangeOperation("array", "indexOf", [[nan], nan]).output,
    encode({ f64: "bff0000000000000" }),
  );
  assert.deepEqual(
    exchangeOperation("set", "iteration", [[minusZero, plusZero, nan, nan]])
      .output,
    encode([plusZero, nan]),
  );
  assert.deepEqual(
    exchangeOperation("map", "iteration", [[["z", false], ["a", true], [
      "z",
      true,
    ]]]).output,
    encode([["z", true], ["a", true]]),
  );
  if (text) {
    const source = "\u212b \ufb03 \uac01 e\u0315\u0300 a\ud800\u0301 \udc00 𝄞";
    for (const form of ["NFC", "NFD", "NFKC", "NFKD"]) {
      const result = exchangeOperation("text", "normalize", [source, form]);
      assert.equal(result.ok, true);
      assert.deepEqual(result.output, encode(source.normalize(form)));
    }
    reject("text", "normalize", ["e\u0301", "NFX"], "range_error");
    reject("text", "normalize", ["e\u0301", "NFC"], "fuel_exhausted", 128);
    const regex = (operation, pattern, flags, input, ...rest) => {
      const result = exchangeOperation("text", operation, [
        pattern,
        flags,
        input,
        ...rest,
      ]);
      assert.equal(result.ok, true);
      return result.output;
    };
    const float64Bits = (value) => {
      const bits = new DataView(new ArrayBuffer(8));
      bits.setFloat64(0, value);
      return bits.getBigUint64(0).toString(16).padStart(16, "0");
    };
    const matchRecord = (match) => ({
      match: Array.from(
        match,
        (part) => part === undefined ? { kind: "undefined" } : part,
      ),
      index: { f64: float64Bits(match.index) },
      groups: match.groups === undefined ? { kind: "undefined" } : match.groups,
    });
    for (
      const [pattern, flags, subject] of [
        ["(?<prefix>a)?b", "g", "ab-b"],
        ["a*?", "gu", "𝄞a"],
        ["^.$", "gmu", "a\r\n\ud800\u2028𝄞"],
        ["z.*X|z", "g", "z".repeat(64)],
        ["(K|S)|\\b", "giu", "Kſ 𝄞k"],
      ]
    ) {
      const value = new RegExp(pattern, flags);
      assert.deepEqual(
        regex("matchAll", pattern, flags, subject),
        encode([...subject.matchAll(value)].map(matchRecord)),
      );
      const replacement = "$$-$&-$1-$<prefix>-$01-$9";
      assert.deepEqual(
        regex("replaceAll", pattern, flags, subject, replacement),
        encode(subject.replaceAll(value, replacement)),
      );
    }
    reject("text", "exec", ["(?=a)a", "", "aa"], "syntax_error");
    reject("text", "exec", ["(a)\\1", "", "aa"], "syntax_error");
    reject("text", "exec", ["(a?)*", "", "aa"], "syntax_error");
    reject("text", "exec", ["^.$", "uu", "a"], "syntax_error");
    reject("text", "exec", [".*", "", "a".repeat(4097)], "range_error");
    reject(
      "text",
      "exec",
      ["z.*X|z", "g", "z".repeat(64)],
      "fuel_exhausted",
      512,
    );
  }
  if (callback) {
    const numeric = (number) => {
      const bits = new DataView(new ArrayBuffer(8));
      bits.setFloat64(0, number);
      return { f64: bits.getBigUint64(0).toString(16).padStart(16, "0") };
    };
    const samples = [9, 4, 1, 4].map(numeric);
    const first = callbacks.get("even");
    const sorted = callbacks.get("ascending numbers");
    assert.deepEqual(
      exchangeOperation("callback", "structured", [
        samples,
        compileKernel("array-flat-map-conditional.ts"),
      ]).output,
      encode([0, 9, 1, 4, 3, 4].map(numeric)),
    );
    assert.deepEqual(
      exchangeOperation("callback", "structured", [
        samples,
        compileKernel("array-for-each-index.ts"),
      ]).output,
      encode(numeric(18)),
    );
    const invalid = JSON.stringify({
      kind: "flat_map",
      body: { kind: "literal", values: [{ kind: "arg", index: 3 }] },
    });
    reject("callback", "structured", [samples, invalid], "invalid_kernel");
    const empty = '{"kind":"flat_map","body":{"kind":"literal","values":[]}}';
    assert.deepEqual(
      exchangeOperation("callback", "structured", [samples, empty]).output,
      encode([]),
    );
    reject("callback", "structured", [samples, empty + " "], "invalid_kernel");

    assert.deepEqual(
      exchangeOperation("callback", "sort", [samples, sorted, entry]).output,
      encode([1, 4, 4, 9].map(numeric)),
    );
    const indexAsValue = scalarModule(2, 2, [], 1);
    assert.deepEqual(
      exchangeOperation("callback", "map", [samples, indexAsValue, entry])
        .output,
      encode([0, 1, 2, 3].map(numeric)),
    );
    reject(
      "callback",
      "find",
      [samples, "fixture name", entry],
      "invalid_callback",
    );
    reject(
      "callback",
      "find",
      [samples, first + "00", entry],
      "invalid_callback",
    );
    reject(
      "callback",
      "find",
      [samples, first, { bigint: "1" }],
      "invalid_callback",
    );
    reject("callback", "find", [samples, sorted, entry], "invalid_callback");
    reject("callback", "find", [[true], first, entry], "invalid_operands");
    reject("callback", "find", [samples, first, entry], "fuel_exhausted", 700);
  }
  reject("array", "with", [[], plusZero, true], "range_error");
  reject("array", "filter", [[true], "fixture predicate"], "unknown_operation");
  reject("map", "get", [[], []], "invalid_operands");
  reject("array", "reverse", [[true]], "fuel_exhausted", 0);
  reject(
    "rows",
    "push",
    ["key", [{ key: "same" }], { key: "same" }],
    "invalid_operands",
  );
  reject(
    "rows",
    "assign field",
    ["key", [{ key: "a" }], "a", "key", "b"],
    "invalid_operands",
  );
  console.log(
    `Replayed ${
      Object.values(counts).reduce((a, b) => a + b, 0)
    } local operation vectors through native and WebAssembly byte for byte.`,
  );
}

if (flowCli) {
  const repository = fileURLToPath(new URL("../../", import.meta.url));
  const source = "row-patterns/samples/private-totals";
  const authored = spawnSync("deno", [
    "run",
    "--frozen",
    "--allow-read",
    "--allow-env",
    "base/pattern-compiler/src/cli.ts",
    "--artifact-view-inputs",
    source + ".ts",
    source + ".lock.json",
    "Private totals",
  ], { cwd: repository, encoding: "utf8" });
  assert.equal(authored.status, 0, authored.stderr);
  const { plan: installed } = JSON.parse(authored.stdout);
  assert.deepEqual(installed.viewInputs.relations, { scores: "issuer" });
  const input = {
    c: { issuer: "ada", value: -Number.MAX_SAFE_INTEGER },
    b: { issuer: "ada", value: 2 },
    hidden: { issuer: "ben", value: 91 },
    a: { issuer: "ada", value: Number.MAX_SAFE_INTEGER },
  };
  const oracle = (viewer) =>
    Object.keys(input).sort()
      .map((key) => input[key])
      .filter((row) => row.issuer === viewer)
      .map((row) => row.value)
      .reduce((total, value) => total + value, 0);
  const read = (viewer, snapshots) => ({
    op: "read",
    actor: { id: viewer, role: "writer" },
    snapshot: {
      scores: Object.fromEntries(
        Object.entries(snapshots).map(([key, row]) => [
          JSON.stringify([row.issuer, key]),
          row,
        ]),
      ),
    },
  });
  assert.equal(
    JSON.parse(exchange(install, JSON.stringify(installed))).ok,
    true,
  );
  for (const viewer of ["ada", "ben", "cy"]) {
    const turn = read(viewer, input);
    const result = roundTrip(JSON.stringify({ ...turn, plan: installed }));
    assert.equal(result.ok, true, JSON.stringify(result));

    assert.equal(result.view.total, oracle(viewer));
    assert.deepEqual(runPrepared(turn), result);
  }
  assert.equal(oracle("ada"), 1, "rounding depends on row-key order");
  const visibleAtBound = Object.fromEntries(
    Array.from(
      { length: 4096 },
      (_, index) => [`row-${index}`, { issuer: "ada", value: 1 }],
    ),
  );
  const bounded = read("ada", { ...visibleAtBound, hidden: input.hidden });
  const atBound = roundTrip(JSON.stringify({ ...bounded, plan: installed }));
  assert.equal(atBound.view.total, 4096);
  assert.deepEqual(runPrepared(bounded), atBound);
  const overflow = read("ada", {
    ...visibleAtBound,
    extra: { issuer: "ada", value: 1 },
  });
  const refused = roundTrip(JSON.stringify({ ...overflow, plan: installed }));
  assert.equal(refused.error.code, "range_error");
  assert.deepEqual(runPrepared(overflow), refused);
  const invalid = structuredClone(installed);
  invalid.view.total.field = "issuer";
  assert.equal(
    JSON.parse(exchange(install, JSON.stringify(invalid))).error.code,
    "invalid_plan",
  );
  assert.equal(
    roundTrip(JSON.stringify({ ...bounded, plan: invalid })).error.code,
    "invalid_plan",
  );
  console.log(
    "Authored installed Number reduction matches JavaScript, native and WebAssembly.",
  );
}

{
  const plan = {
    tables: {
      visits: {
        fields: {
          issuer: "string",
          place: "string",
          likes: "integer",
          ordinal: "integer",
        },
        read: "issuer",
        write: "issuer",
      },
    },
    events: {},
    view: {
      places: {
        $: "rollup",
        rows: { $: "rows", table: "visits" },
        key: "place",
        totals: ["likes"],
        sort: [{ field: "count", desc: true }, { field: "likes", desc: true }],
        tie: "ordinal",
        inputLimit: 4,
        limit: 3,
      },
    },
  };
  const visits = {
    '["ada","a"]': { issuer: "ada", place: "Pita", likes: 3, ordinal: 7 },
    '["ada","b"]': { issuer: "ada", place: "Pita", likes: 1, ordinal: 6 },
    '["ada","c"]': { issuer: "ada", place: "Soup", likes: 4, ordinal: 1 },
    '["ada","d"]': { issuer: "ada", place: "Curry", likes: 4, ordinal: 3 },
    '["ben","a"]': { issuer: "ben", place: "Pita", likes: 90, ordinal: 0 },
  };
  assert.equal(JSON.parse(exchange(install, JSON.stringify(plan))).ok, true);
  for (
    const [id, expected] of [
      ["ada", [
        { $key: "Pita", count: 2, likes: 4 },
        { $key: "Soup", count: 1, likes: 4 },
        { $key: "Curry", count: 1, likes: 4 },
      ]],
      ["ben", [{ $key: "Pita", count: 1, likes: 90 }]],
      ["cy", []],
    ]
  ) {
    const turn = {
      op: "read",
      actor: { id, role: "reader" },
      snapshot: { visits },
    };
    const result = roundTrip(JSON.stringify({ ...turn, plan }));
    assert.equal(result.ok, true, JSON.stringify(result));
    assert.deepEqual(result.view.places, expected);
    assert.deepEqual(runPrepared(turn), result);
  }
  const overBound = {
    op: "read",
    actor: { id: "ada", role: "reader" },
    snapshot: {
      visits: {
        ...visits,
        '["ada","e"]': { issuer: "ada", place: "Pita", likes: 1, ordinal: 8 },
      },
    },
  };
  const refusal = roundTrip(JSON.stringify({ ...overBound, plan }));
  assert.equal(refusal.error.code, "range_error");
  assert.deepEqual(runPrepared(overBound), refusal);
  console.log(
    "Native, one-shot and prepared WebAssembly rollups match three audience oracles and the input bound.",
  );
}
