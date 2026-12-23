import { removeDirectory } from "@commonfabric/test-support/remove-directory";
import { describe, it } from "@commonfabric/test-support/test";
import { expect } from "@std/expect";
import { fromFileUrl } from "@std/path";
import { crateMembers, loadCargoSuites } from "./cargo.ts";

/** The root of this checkout, wherever the tests run from. */
const ROOT = fromFileUrl(new URL("../../", import.meta.url)).replace(/\/$/, "");

describe("cargo", () => {
  describe("loadCargoSuites()", () => {
    it("returns a suite over the CI library's tests of its Rust support", async () => {
      const [suite] = await loadCargoSuites(ROOT);
      expect(suite?.id).toBe("ci-cargo");
      expect(suite?.needs).toEqual(["deno", "cargo"]);
      expect(suite?.units).toEqual(["base/ci/test/cargo/cargo-suite.test.ts"]);
    });

    it("returns the runtime's suites, each crate measured by its own targets", async () => {
      const suites = await loadCargoSuites(ROOT);
      expect(suites.map(({ id, needs }) => [id, needs])).toEqual([
        ["ci-cargo", ["deno", "cargo"]],
        ["cargo", ["deno", "cargo"]],
        ["cargo-ignored", ["deno", "cargo"]],
        ["cargo-checks", ["deno", "cargo"]],
        ["runtime-python", ["deno", "binaryen", "wasm-tools"]],
        ["browser-budget", ["deno", "cargo", "binaryen"]],
        ["cargo-faults", ["deno", "cargo"]],
        ["cargo-clock", ["deno", "cargo"]],
      ]);
      const byId = new Map(suites.map((suite) => [suite.id, suite]));
      const harness = "runtime/core/harness/cf-harness/tests";
      expect(byId.get("cargo")?.units).toContain(
        "runtime/core/exec/tests/topics_scale.rs",
      );
      expect(byId.get("cargo-ignored")?.units).toEqual([
        `${harness}/fabric.rs`,
        `${harness}/release.rs`,
      ]);
      expect(byId.get("cargo-faults")?.units).toEqual([
        "runtime/core/harness/cf-harness/src/lib.rs",
        `${harness}/faults.rs`,
        `${harness}/providers.rs`,
      ]);
      expect(byId.get("cargo-clock")?.units).toEqual([`${harness}/clock.rs`]);
      expect(byId.get("cargo")?.units).toContain(`${harness}/providers.rs`);
      expect(byId.get("cargo")?.units).not.toContain(`${harness}/clock.rs`);
      const crates = new Set(
        (await crateMembers(ROOT)).map(({ name }) => name),
      );
      const measured = byId.get("cargo")?.measured ?? [];
      expect(measured.length).toBeGreaterThan(0);
      for (const { member, units } of measured) {
        expect([member, crates.has(member)]).toEqual([member, true]);
        expect(units.every((unit) => unit.startsWith(`${member}/`))).toBe(true);
      }
      // The host's build of a crate written for wasm32 alone holds none of it.
      expect(measured.map(({ member }) => member)).not.toContain(
        "runtime/core/wasm",
      );
    });

    it("reaches a build through the crates it builds and a lint through nothing", async () => {
      const suites = await loadCargoSuites(ROOT);
      const reached = (id: string, file: string) =>
        suites.find((suite) => suite.id === id)!.unitsForChange!(
          new Set([file]),
        );
      // The browser module is built from the operation library, and not
      // from the server.
      expect(reached("browser-budget", "runtime/core/oplib/src/lib.rs"))
        .toEqual(["browser-startup-budget"]);
      expect(reached("browser-budget", "runtime/core/server/src/lib.rs"))
        .toEqual([]);
      const checks = reached("cargo-checks", "runtime/core/kernel/src/lib.rs");
      expect(checks).toContain("wasm-library-tests");
      expect(checks).toContain("native-compiler-agreement");
      for (
        const file of [
          "runtime/core/store/src/binding/connection.rs",
          "runtime/core/server/src/directory/routing.rs",
          "patterns/apps/topics/board.ts",
          "patterns/system/fabrichat/rows.tsx",
          "patterns/apps/lunch-poll/main.tsx",
          "patterns/system/home/model.ts",
          "runtime/client/bench/work-limits.json",
          "runtime/client/scripts/reviewed-actions.rs",
          "runtime/client/src/trusted/interaction.ts",
          "runtime/core/Cargo.toml",
          "runtime/core/rust-toolchain.toml",
          "deno.jsonc",
          "deno.lock",
          "runtime/client/deno.jsonc",
          "runtime/client/integration/browser.ts",
          "runtime/client/src/address/mod.ts",
        ]
      ) {
        expect([file, reached("cargo-checks", file).includes("work-limits")])
          .toEqual([file, true]);
      }
      expect(reached("cargo-checks", "patterns/apps/calendar/main.tsx"))
        .not.toContain("work-limits");
      expect(checks.filter((name) => /^cargo-(fmt|clippy)/.test(name)))
        .toEqual([]);
    });

    it("gives each crate's coverage member its counted Rust files alone", async () => {
      const abi = (await crateMembers(ROOT)).find(({ name }) =>
        name === "runtime/core/abi"
      );
      expect(abi?.sources).toContain("runtime/core/abi/src/batch.rs");
      // The crate's directory holds TypeScript its tests do not run, and
      // tests the figures do not count.
      expect(abi?.sources.filter((file) => !file.endsWith(".rs"))).toEqual([]);
      expect(abi?.sources.filter((file) => file.includes("/tests/")))
        .toEqual([]);
    });

    it("throws for a tree without those tests", async () => {
      const root = await Deno.makeTempDir();
      try {
        await expect(loadCargoSuites(root)).rejects.toThrow(
          "base/ci/test/cargo holds no tests",
        );
      } finally {
        await removeDirectory(root);
      }
    });
  });
});
