/**
 * Mutates copies of real production sources for T-SERVER-11. Cross-layer
 * fixture checks live here so the base tests can run independently.
 */

import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { checkHostBoundary, hostSources } from "./check-host-boundary.ts";

describe("check-host-boundary", () => {
  const server = "runtime/core/server/src/exec_core.rs";
  const client = "runtime/client/src/host/transport.ts";

  it("checks the production sources in every compiled row package", () => {
    const sources = new Map(hostSources());
    expect(checkHostBoundary(sources)).toBe(sources.size);
    const roots = new Set(
      [...sources.keys()].map((path) => path.split("/src/")[0]),
    );
    expect(roots).toEqual(
      new Set([
        "runtime/core/address",
        "runtime/core/fetch",
        "runtime/core/cf",
        "runtime/core/client",
        "runtime/core/cose",
        "runtime/core/identity",
        "runtime/core/kernel",
        "runtime/core/ir",
        "runtime/core/oplib",
        "runtime/core/verify",
        "runtime/core/compiler",
        "runtime/core/reference",
        "runtime/core/store",
        "runtime/core/exec",
        "runtime/core/abi",
        "runtime/core/protocol",
        "runtime/core/wasm",
        "runtime/core/server",
        "runtime/client",
      ]),
    );
  });

  it("reports workload names in the compiler and reference evaluator", () => {
    const sources = new Map(hostSources());
    for (
      const [path, change] of [
        ["runtime/core/compiler/src/cli.rs", 'const RELATION: &str = "links";'],
        [
          "runtime/core/compiler/src/table.rs",
          'const RELATION: &str = "selection";',
        ],
        ["runtime/core/reference/src/lib.rs", "fn load_lunch_poll() {}"],
      ]
    ) {
      const source = sources.get(path);
      if (!source) throw new Error(`Missing source ${path}`);
      const line = source.split("\n").length + 1;
      expect(() => checkHostBoundary([[path, source + "\n" + change]]))
        .toThrow(`${path}:${line} forbidden workload name`);
    }
  });

  it("fails T-SERVER-11 when a host gains a pattern relation or workload name", () => {
    const sources = new Map(hostSources());
    for (
      const [path, change] of [
        [server, 'const RELATION: &str = "votes";'],
        [server, "fn load_lunch_poll() {}"],
        [server, "const TOPICS: u32 = 0;"],
        [client, 'const pattern = "lunch-poll";'],
        [client, "const openFabriChat = true;"],
        [client, 'const name = "mixed-board";'],
        [client, "const mixedList = [];"],
        [client, 'const home = "Home";'],
      ]
    ) {
      const source = sources.get(path);
      if (!source) throw new Error(`Missing host source ${path}`);
      expect(() => checkHostBoundary([[path, source]])).not.toThrow();
      const line = source.split("\n").length + 1;
      expect(() => checkHostBoundary([[path, source + "\n" + change]]))
        .toThrow(`${path}:${line} forbidden workload name`);
    }
  });

  it("rejects fixed SSA slots and instruction matching in host adapters", () => {
    const sources = new Map(hostSources());
    for (
      const [path, change] of [
        [server, "if row == ValueId(3) {}"],
        [server, "let ops = body.instructions.as_slice();"],
        [server, "let body = &plan.functions[index].body;"],
        [server, "if let Operation::RowGet { .. } = op {}"],
        [client, "if (ssaSlot === 2) return;"],
        [client, "if (slot === 4) return;"],
        [client, "const result = slots[7];"],
        [client, "switch (op.opcode) {}"],
      ]
    ) {
      const source = sources.get(path);
      if (!source) throw new Error(`Missing host source ${path}`);
      expect(() => checkHostBoundary([[path, source + "\n" + change]]))
        .toThrow("forbidden plan interpretation");
    }
  });

  it("allows dynamic renderer slots and the core's own evaluator", () => {
    expect(checkHostBoundary([
      ["runtime/client/src/render/renderer.ts", "owner.slots[parent.slot]"],
      ["runtime/core/exec/src/scalar.rs", "for op in &body.instructions {}"],
    ])).toBe(2);
  });

  it("keeps the base search vectors identical to the operation library's", () => {
    const read = (path: string) =>
      Deno.readTextFileSync(new URL(path, import.meta.url));
    expect(read("../base/pattern-language/test/vectors/search.json"))
      .toBe(read("../runtime/core/oplib/vectors/search.json"));
  });
});
