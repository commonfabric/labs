/** Records a deterministic corpus and independent expectations for its results. */

// The replay runs in Node.
// deno-lint-ignore no-external-import
import assert from "node:assert/strict";
// deno-lint-ignore no-external-import
import { Buffer } from "node:buffer";

import {
  array,
  batch,
  boolean,
  byte,
  header,
  int,
  join,
  number,
  observations,
  operation,
  record,
  response,
  text,
  u32,
  u64,
} from "./wire.mjs";

export const seed = 0x43524632;
export const generatedFunctions = 64;
export const lanes = 32;
export const mutantCase = "text compare U+10000 against U+E000";

/** Records requests once, preserving response assertions alongside the bytes. */
export function corpus(sample, generated, flows, unknownPolicy) {
  const calls = [];
  const add = (opcode, name, bytes, check) => {
    calls.push({ opcode, name, bytes, check });
  };
  const fail = (opcode, name, bytes, code) => {
    add(opcode, name, bytes, (reply) => response(reply, code));
  };
  const install = (name, bytes, handle) => {
    add(0, name, bytes, (reply) => {
      const result = response(reply);
      assert.equal(result.u32(), handle);
      assert.deepEqual(
        result.take(32),
        bytes.subarray(header.length, header.length + 32),
      );
      result.finish();
    });
  };
  install("install hand-written plan", sample, 1);
  const wrongDigest = Buffer.from(sample);
  wrongDigest[header.length] ^= 1;
  fail(
    0,
    "reject wrong digest without discarding installed plan",
    wrongDigest,
    "digest_mismatch",
  );
  fail(0, "reject trailing plan bytes", join(sample, byte(0)), "invalid_plan");
  install("deduplicate hand-written install", sample, 1);
  install("install generated plan", generated, 2);

  const label = [[{ user: "parity-reader" }]];
  const selection = [
    [[boolean(false), 1], [int(7)], [int(12)]],
    [[boolean(true), 1], [int(7)], [int(12)]],
  ];
  const selectionRequest = batch(1, 0, selection, 100, [label]);
  add(
    1,
    "hand-written branch labels result and fuel",
    selectionRequest,
    (reply) => {
      const results = observations(reply);
      assert.deepEqual(results.map(({ value }) => value), [12n, 7n]);
      for (const result of results) {
        assert.deepEqual(result.label, label);
        assert.deepEqual(result.fuelLabel, label);
        assert.equal(result.fuel, 5n);
      }
    },
  );
  const strings = [
    "\ufeff",
    "\ud800",
    "\udfff",
    "\u{10000}",
    "\ufeff\udc00\u{10000}\ud800",
  ];
  add(
    1,
    "hand-written text identity preserves all code units",
    batch(1, 1, strings.map((s) => [[text(s)]])),
    (reply) => {
      assert.deepEqual(observations(reply).map(({ value }) => value), strings);
    },
  );
  add(
    1,
    "hand-written division returns values and per-lane faults",
    batch(1, 2, [
      [[int(5)], [int(0)]],
      [[int(-(2n ** 63n))], [int(-1)]],
      [[int(2n ** 53n + 1n)], [int(1)]],
    ]),
    (reply) => {
      assert.deepEqual(
        observations(reply).map(({ value, fault }) => [value, fault]),
        [
          [undefined, 4],
          [undefined, 2],
          [2n ** 53n + 1n, undefined],
        ],
      );
    },
  );
  add(
    1,
    "fuel exhaustion preserves lane and label",
    batch(1, 0, selection, 2, [label]),
    (reply) => {
      for (const result of observations(reply)) {
        assert.equal(result.fault, 0);
        assert.deepEqual(result.label, label);
      }
    },
  );
  add(
    1,
    "leaving a nested branch retains the enclosing loop",
    batch(1, 3, selection, 100, [label]),
    (reply) => {
      assert.deepEqual(observations(reply).map(({ value }) => value), [
        13n,
        8n,
      ]);
    },
  );
  fail(1, "unknown installed plan", batch(99, 0, []), "unknown_handle");
  fail(1, "unknown installed function", batch(1, 99, []), "unknown_handle");
  fail(
    1,
    "reject a wrongly typed argument",
    batch(1, 1, [[[int(1)]]]),
    "invalid_arguments",
  );
  fail(
    1,
    "reject a truncated or oversized batch",
    join(header, u32(1), u32(1), u64(100), u32(0), u32(4_097)),
    "limit_exceeded",
  );
  fail(
    1,
    "reject trailing batch bytes",
    join(batch(1, 1, []), byte(0)),
    "invalid_encoding",
  );

  let planState = seed;
  let inputState = 0x7363616c;
  const next = (state) => (Math.imul(state, 1_664_525) + 1_013_904_223) >>> 0;
  const draw = () => {
    inputState = next(inputState);
    return BigInt((inputState >>> 16) - 32_768);
  };
  for (let entry = 0; entry < generatedFunctions; entry += 2) {
    planState = next(planState);
    const constant = BigInt(((planState >>> 16) % 17) + 1);
    const fn = [
      (value) => value + constant,
      (value) => value - constant,
      (value) => value * constant,
      (value) => value % constant,
    ][(planState >>> 24) % 4];
    const helperInputs = [];
    const callerInputs = [];
    const helperExpected = [];
    const callerExpected = [];
    for (let lane = 0; lane < lanes; lane++) {
      const left = draw();
      const right = draw();
      helperInputs.push([[int(left)]]);
      callerInputs.push([[int(left)], [int(right)]]);
      helperExpected.push(fn(left));
      callerExpected.push(fn(left) + right);
    }
    for (
      const [id, input, expected] of [
        [entry, helperInputs, helperExpected],
        [entry + 1, callerInputs, callerExpected],
      ]
    ) {
      add(1, `generated function ${id}`, batch(2, id, input), (reply) => {
        assert.deepEqual(
          observations(reply).map(({ value }) => value),
          expected,
        );
      });
    }
  }

  const op = (name, family, operationName, args, check) => {
    add(3, name, operation(family, operationName, args), (reply) => {
      const result = response(reply);
      assert.ok(result.u64() > 0n, "operation charges fuel");
      check(result.data());
      result.finish();
    });
  };
  const exact = (expected) => (value) => assert.deepEqual(value, expected);
  op(mutantCase, 0, "compare", [text("\u{10000}"), text("\ue000")], exact(1n));
  for (const value of ["\ue001", "\uf8ff", "\uffff"]) {
    op(
      `text compare astral against U+${value.charCodeAt(0).toString(16)}`,
      0,
      "compare",
      [text(value), text("\u{10000}")],
      exact(-1n),
    );
  }
  op("text concatenation preserves unpaired surrogates", 0, "concat", [
    text("\ufeff\ud800"),
    text("x\udfff"),
  ], exact("\ufeff\ud800x\udfff"));
  op("text compare unpaired surrogate against astral", 0, "compare", [
    text("\ud800"),
    text("\u{10000}"),
  ], exact(-1n));
  op("number divide preserves negative zero", 1, "divide", [
    number(-0),
    number(1),
  ], exact(-0));
  op("number divide produces canonical NaN", 1, "divide", [
    number(0),
    number(0),
  ], exact(NaN));
  op(
    "number propagates canonical NaN",
    1,
    "add",
    [number(NaN), number(0)],
    exact(NaN),
  );
  op("integer addition above binary64 exact range", 1, "add", [
    int(2n ** 53n),
    int(1),
  ], exact(2n ** 53n + 1n));
  op("integer addition reaches signed maximum", 1, "add", [
    int(2n ** 63n - 2n),
    int(1),
  ], exact(2n ** 63n - 1n));
  op("integer addition reaches signed minimum", 1, "add", [
    int(-(2n ** 63n) + 1n),
    int(-1),
  ], exact(-(2n ** 63n)));
  fail(
    3,
    "integer overflow",
    operation(1, "add", [int(2n ** 63n - 1n), int(1)]),
    "range_error",
  );
  fail(
    3,
    "reject noncanonical NaN",
    operation(1, "add", [join(byte(3), u64(0x7ff8000000000001n)), number(0)]),
    "invalid_encoding",
  );
  fail(
    3,
    "operation fuel exhaustion",
    operation(1, "power", [number(2), number(3)], 1),
    "fuel_exhausted",
  );
  fail(
    3,
    "unsupported ABI version",
    join(header.subarray(0, 4), byte(2)),
    "unsupported_frame",
  );
  fail(3, "empty ABI frame", new Uint8Array(), "unsupported_frame");
  const units = array(Array.from({ length: 4_096 }, () => byte(0)));
  fail(
    3,
    "reject an oversized decoded operation argument tree",
    operation(6, "concat", [array(new Array(33).fill(units))]),
    "limit_exceeded",
  );
  op(
    "soft-float power",
    1,
    "power",
    [number(2), number(-1074)],
    exact(Number.MIN_VALUE),
  );
  op("soft-float exponential", 1, "exp", [number(0.875)], (value) => {
    assert.ok(Math.abs(value - Math.exp(0.875)) < 1e-15);
  });
  op("regexp Unicode astral character", 2, "test", [
    text("^.$"),
    text("u"),
    text("\u{10000}"),
  ], exact(true));
  op("regexp anchored alternative", 2, "test", [
    text("^(ab|cd)+$"),
    text(""),
    text("abcd"),
  ], exact(true));
  fail(
    3,
    "regexp refuses unsupported lookbehind",
    operation(2, "test", [text("(?<=x)y"), text(""), text("xy")]),
    "syntax_error",
  );
  op("text search scores and spans", 3, "searchText", [
    array([
      record([["id", text("one")], ["fields", array([text("café lemon")])]]),
    ]),
    text("café"),
    record([]),
  ], (hits) => {
    assert.equal(hits.length, 1);
    assert.equal(hits[0].row, "one");
    assert.ok(hits[0].score > 0);
    assert.deepEqual(hits[0].spans, [{ field: 0, start: 0, end: 4 }]);
  });
  const vector = (...values) => array(values.map(number));
  op(
    "vector nearest uses binary32 components and stable result order",
    3,
    "nearest",
    [
      array([vector(3, 4), vector(0, 0), vector(0, 0)]),
      vector(0, 0),
      record([["metric", text("euclidean")]]),
    ],
    exact([{ row: 1, distance: 0 }, { row: 2, distance: 0 }, {
      row: 0,
      distance: 5,
    }]),
  );

  fail(
    3,
    "CORE-21 rejects a detached single-row push",
    operation(10, "push", [
      text("id"),
      array([]),
      record([["id", text("one")]]),
    ]),
    "unknown_operation",
  );
  add(
    2,
    "CORE-99 allows, refuses, and defers portable policy pairs",
    flows,
    (reply) => {
      const result = response(reply);
      assert.deepEqual(result.list(() => result.byte()), [
        1,
        0,
        0,
        2,
        2,
        2,
        2,
        2,
        2,
        2,
      ]);
      result.finish();
    },
  );
  const unorderedPolicies = Buffer.from(flows);
  const firstPolicyId = header.length + 1;
  assert.equal(unorderedPolicies[firstPolicyId], 4);
  unorderedPolicies[firstPolicyId] = 43;
  fail(
    2,
    "CORE-99 refuses noncanonical portable policy order",
    unorderedPolicies,
    "invalid_encoding",
  );
  fail(
    2,
    "CORE-99 refuses trailing bytes after the portable flow request",
    join(flows, byte(0)),
    "invalid_encoding",
  );
  fail(
    2,
    "CORE-99 reports an unknown policy even in a dynamic join",
    unknownPolicy,
    "unknown_policy",
  );

  add(4, "reset installed plans", Buffer.alloc(0), exact(Buffer.alloc(0)));
  install("install a different plan after reset", generated, 3);
  fail(
    1,
    "reject the old evaluation after reset and reinstall",
    selectionRequest,
    "unknown_handle",
  );
  install("reinstall the original plan after reset", sample, 4);
  fail(
    1,
    "reject the old evaluation after reinstalling the original plan",
    selectionRequest,
    "unknown_handle",
  );
  add(
    1,
    "evaluate the original plan with its new handle",
    batch(4, 0, selection, 100, [label]),
    (reply) => {
      assert.deepEqual(observations(reply).map(({ value }) => value), [
        12n,
        7n,
      ]);
    },
  );
  return calls;
}
