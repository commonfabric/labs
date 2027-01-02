import { describe, it } from "@commonfabric/test-support/test";
import { expect } from "@std/expect";
import { fromFileUrl } from "@std/path";
import { repositoryFiles } from "../repository-files.ts";
import {
  COMPILER_TESTS,
  loadNativeSuites,
  nativeTest,
  VECTOR_TESTS,
} from "./native.ts";

/** The root of this checkout, wherever the tests run from. */
const ROOT = fromFileUrl(new URL("../../", import.meta.url)).replace(/\/$/, "");

describe("native", () => {
  describe("nativeTest()", () => {
    it("returns true for the tests the runtime's suites and checks run", () => {
      for (
        const file of [
          "patterns/examples/learn/38-practice-room/beats.test.mts",
          "patterns/showcase/dice/main.test.tsx",
          "patterns/showcase/iframe-guests.test.mts",
          "runtime/client/src/protocol/codec.test.ts",
          "runtime/shell/test/row-host-browser.test.ts",
          "runtime/harness-console/test/console.browser.test.ts",
          "runtime/core/workloads/mail/main.test.ts",
          "runtime/core/wasm/collaborative.test.mjs",
        ]
      ) {
        expect([file, nativeTest(file)]).toEqual([file, true]);
      }
    });

    it("returns false for a package's other tests and for files that are not tests", () => {
      for (
        const file of [
          "runtime/shell/test/location.test.ts",
          "runtime/client/src/protocol/codec.ts",
          "patterns/showcase/dice/main.tsx",
          "base/pattern-language/test/links.test.ts",
        ]
      ) {
        expect([file, nativeTest(file)]).toEqual([file, false]);
      }
    });
  });

  describe("loadNativeSuites()", () => {
    const context = {
      root: ROOT,
      outputDir: "/output",
      spoolDir: "/spool",
      baseRef: "origin/main",
    };

    it("returns the runtime's suites with what each needs", async () => {
      const suites = await loadNativeSuites(ROOT);
      expect(suites.map(({ id, needs }) => [id, needs])).toEqual([
        ["native", ["deno", "browser", "cargo", "binaryen"]],
        ["native-webkit", ["deno", "browser", "cargo", "binaryen", "webkit"]],
        ["patterns", ["deno", "cargo"]],
        ["native-checks", ["deno", "browser", "cargo"]],
      ]);
      const [native, webkit] = suites;
      expect(webkit?.units).toEqual([
        "runtime/client/src/guest/t-client-16.browser.test.ts",
        "runtime/client/src/identity/device-key.browser.test.ts",
        "runtime/shell/test/row-entry.test.ts",
        "runtime/shell/test/row-host-browser.test.ts",
      ]);
      expect(native?.units).toContain(
        "runtime/client/src/protocol/codec.test.ts",
      );
      expect(native?.units).not.toContain(
        "runtime/shell/test/row-host-browser.test.ts",
      );
    });

    it("runs each test that asks for WebKit where WebKit is installed", async () => {
      const suites = await loadNativeSuites(ROOT);
      const asking = [];
      for (const file of suites.flatMap(({ units }) => units)) {
        if (!/\.test\.m?ts$/.test(file)) continue;
        const source = await Deno.readTextFile(`${ROOT}/${file}`);
        if (source.includes('playwrightInstalled("webkit")')) asking.push(file);
      }
      const webkit = suites.find(({ id }) => id === "native-webkit");
      expect(asking.sort()).toEqual([...webkit!.units].sort());
    });

    it("reaches the tests that start the compiler through its sources", async () => {
      const native = (await loadNativeSuites(ROOT))
        .find(({ id }) => id === "native")!;
      const compared = "base/pattern-language/test/harness/compare.test.ts";
      const declared = "base/pattern-language/test/table-parity.test.ts";
      expect(native.units).toContain(compared);
      expect(native.units).toContain(declared);
      const reached = (file: string) => native.unitsForChange!(new Set([file]));
      const both = [compared, declared];
      expect(reached("runtime/core/compiler/src/types/calls.rs")).toEqual(both);
      // The compiler is built with the operation library, not with the server.
      expect(reached("runtime/core/oplib/src/lib.rs")).toEqual(both);
      expect(reached("runtime/core/server/src/lib.rs")).toEqual([]);
      expect(reached("base/pattern-language/src/authoring.ts")).toEqual(both);
      expect(reached("base/pattern-language/test/harness/refused.tsv"))
        .toEqual([compared]);
      expect(reached("runtime/client/src/render/sinks.ts")).toEqual([declared]);
    });

    it("names files that exist as what the compiler's tests read", async () => {
      const files = await repositoryFiles(ROOT);
      for (const path of Object.values(COMPILER_TESTS).flat()) {
        expect(files.some((file) => file.startsWith(path))).toBe(true);
      }
    });

    it("reaches the tests that read a shared vector, and no other, from a change to it", async () => {
      const native = (await loadNativeSuites(ROOT))
        .find(({ id }) => id === "native")!;
      const reached = (path: string) => [
        ...native.unitsForChange!(new Set([path])),
      ];
      const messages = reached("runtime/core/abi/vectors/messages.json");
      expect(messages).toContain("runtime/client/conformance/vectors.test.ts");
      expect(messages).toContain("runtime/client/src/protocol/codec.test.ts");
      expect(messages).not.toContain(
        "runtime/client/src/identity/delegation.test.ts",
      );
      expect(reached("runtime/core/identity/tests/vectors/delegations.json"))
        .toContain("runtime/client/src/identity/delegation.test.ts");
      expect(reached("runtime/core/abi/browser-wire.md")).toEqual([]);
      for (const test of Object.values(VECTOR_TESTS).flat()) {
        expect(native.units).toContain(test);
      }
    });

    it("names every test that imports a shared vector", async () => {
      const native = (await loadNativeSuites(ROOT))
        .find(({ id }) => id === "native")!;
      const sources = await Promise.all(
        native.units.map(async (test) =>
          [test, await Deno.readTextFile(`${ROOT}/${test}`)] as const
        ),
      );
      // This one imports them through the module of the checks.
      const indirect = "runtime/client/conformance/vectors.test.ts";
      for (const [directory, tests] of Object.entries(VECTOR_TESTS)) {
        const imported = directory.replace(/^runtime\//, "/");
        expect(
          sources.filter(([, source]) => source.includes(imported))
            .map(([test]) => test).sort(),
        ).toEqual(tests.filter((test) => test !== indirect).sort());
      }
    });

    it("runs each pattern test by itself and records it under its path", async () => {
      const patterns = (await loadNativeSuites(ROOT))
        .find(({ id }) => id === "patterns")!;
      const unit = "patterns/showcase/dice/main.test.tsx";
      expect(patterns.units).toContain(unit);
      expect(patterns.units.every((one) => /\.test\.tsx?$/.test(one)))
        .toBe(true);
      const [invocation, ...others] = await patterns.command(
        [{ unit, skip: [] }],
        context,
      );
      expect(others).toEqual([]);
      expect(invocation?.command.slice(0, 3)).toEqual(["bin/cf", "test", unit]);
      expect(invocation?.exitStatus).toEqual({
        k: "pattern",
        s: "patterns",
        n: unit,
      });
      expect(
        patterns.locate({ test: { k: "pattern", s: "patterns", n: unit } }),
      ).toEqual({ level: "unit", unit });
      expect(
        patterns.locate({
          test: { k: "pattern", s: "patterns", n: "patterns/gone.test.tsx" },
        }),
      ).toBeUndefined();
    });
  });
});
