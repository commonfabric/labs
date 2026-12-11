import { assertEquals, assertThrows } from "@std/assert";
import { test } from "@commonfabric/test-support/test";

import { compileArrayKernel } from "../src/array-kernel.ts";

test("array kernel lowers a local loop without evaluating the source", () => {
  assertEquals(
    compileArrayKernel(`
    export default function sum(values: number[]) {
      let total = -0;
      for (const value of values) total += value;
      return total;
    }
  `),
    {
      kind: "fold",
      initial: { kind: "number", bits: "8000000000000000" },
      step: {
        kind: "binary",
        op: "add",
        left: { kind: "arg", index: 0 },
        right: { kind: "arg", index: 1 },
      },
    },
  );
});

test("array kernels refuse external state and executable callback bodies", () => {
  assertThrows(
    () =>
      compileArrayKernel(`
      export default function bad(values: number[]) {
        let total = 0;
        values.forEach((value) => { globalThis.total = value });
        return total;
      }
    `),
    Error,
    "Only the local accumulator may be updated",
  );
  assertThrows(
    () =>
      compileArrayKernel(`
      export default function bad(values: number[]) {
        return values.flatMap((value) => [value, secret]);
      }
    `),
    Error,
    "cannot capture an outer value",
  );
  assertThrows(
    () =>
      compileArrayKernel(`
      export default function bad(values: number[]) {
        return values.flatMap((value) => [value, ...values]);
      }
    `),
    Error,
    "Unsupported scalar expression",
  );
});
