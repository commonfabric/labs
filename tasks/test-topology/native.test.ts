import { describe, it } from "@commonfabric/test-support/test";
import { expect } from "@std/expect";
import { fromFileUrl } from "@std/path";
import { loadNativeSuites, nativeTest } from "./native.ts";

/** The root of this checkout, wherever the tests run from. */
const ROOT = fromFileUrl(new URL("../../", import.meta.url)).replace(/\/$/, "");

describe("native", () => {
  describe("nativeTest()", () => {
    it("returns true for the tests the runtime's suites and checks run", () => {
      for (
        const file of [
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

    it("reaches the test of the compiled fixtures through the compiler", async () => {
      const native = (await loadNativeSuites(ROOT))
        .find(({ id }) => id === "native")!;
      const compared = "base/pattern-language/test/harness/compare.test.ts";
      expect(native.units).toContain(compared);
      const reached = (file: string) => native.unitsForChange!(new Set([file]));
      expect(reached("runtime/core/compiler/src/types/calls.rs"))
        .toEqual([compared]);
      // The compiler is built with the operation library, not with the server.
      expect(reached("runtime/core/oplib/src/lib.rs")).toEqual([compared]);
      expect(reached("runtime/core/server/src/lib.rs")).toEqual([]);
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
