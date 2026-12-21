/// <reference lib="deno.unstable" />

import { expect } from "@std/expect";
import plugin from "./lint-spread-arguments.ts";
import { describe, it } from "@commonfabric/test-support/test";

/** The source text of each spread the rule reports in `source`. */
function reported(source: string): string[] {
  return Deno.lint.runPlugin(plugin, "sample.ts", source).map((diagnostic) =>
    source.slice(...diagnostic.range)
  );
}

describe("lint-spread-arguments", () => {
  it("reports a spread into `push`, `unshift`, and `splice` on any object", () => {
    expect(reported(`
      records.push(...more);
      lane.records.unshift(...more);
      held?.splice(0, 0, ...more);
    `)).toEqual(["...more", "...more", "...more"]);
  });

  it("reports a spread into `Math.max`, `Math.min`, and `String.fromCharCode`", () => {
    expect(reported(`
      Math.max(...times);
      Math.min(0, ...times);
      String.fromCharCode(...bytes);
      String.fromCodePoint(...points);
    `)).toEqual(["...times", "...times", "...bytes", "...points"]);
  });

  it("reports each spread of a call that has two", () => {
    expect(reported("Math.max(1, ...names, ...members);")).toEqual([
      "...names",
      "...members",
    ]);
  });

  it("reports each spread into Array.of and typed-array factories", () => {
    expect(reported(`
      Array.of(1, ...items);
      Uint8Array.of(...payload, ...signature);
      Uint8ClampedArray.of(...pixels);
      Float16Array.of(...samples);
      BigInt64Array.of(...values);
    `)).toEqual([
      "...items",
      "...payload",
      "...signature",
      "...pixels",
      "...samples",
      "...values",
    ]);
  });

  it("returns nothing for the same calls without a spread", () => {
    expect(reported(`
      records.push(record);
      Uint8Array.of(1, 2);
      Uint8Array.from(bytes);
      Math.max(most, seconds);
      String.fromCharCode(byte);
      for (const record of more) records.push(record);
    `)).toEqual([]);
  });

  it("returns nothing for a spread into another call or an array", () => {
    expect(reported(`
      path.join(root, ...segments);
      console.log(...parts);
      max(...times);
      Other.max(...times);
      Other.of(...items);
      records[push](...more);
      const all = [...records, ...more];
    `)).toEqual([]);
  });

  it("returns nothing for a spread into a private method of that name", () => {
    expect(reported(`
      class Queue {
        #push(...items) {}
        add(more) {
          this.#push(...more);
        }
      }
    `)).toEqual([]);
  });
});
