import { removeDirectory } from "@commonfabric/test-support/remove-directory";
import { describe, it } from "@commonfabric/test-support/test";
import { expect } from "@std/expect";
import { fromFileUrl } from "@std/path";
import { census, standIn } from "@commonfabric/ci/selection/census";
import { emptyManifest } from "@commonfabric/ci/selection/manifest";
import { deriveDials } from "@commonfabric/ci/selection/policy";
import { testIdentityKey } from "@commonfabric/test-support/records";
import { LABS_DIALS } from "../ci-repository.ts";
import { crateMembers, loadCargoSuites } from "./cargo.ts";

/** The root of this checkout, wherever the tests run from. */
const ROOT = fromFileUrl(new URL("../../", import.meta.url)).replace(/\/$/, "");

const DIALS = deriveDials(LABS_DIALS);

describe("cargo", () => {
  describe("loadCargoSuites()", () => {
    it("returns a suite over the CI library's tests of its Rust support", async () => {
      const [suite] = await loadCargoSuites(ROOT);
      expect(suite?.id).toBe("ci-cargo");
      expect(suite?.needs).toEqual(["deno", "cargo"]);
      expect(suite?.units).toEqual([
        "base/ci/test/cargo/cargo-suite.test.ts",
        "base/ci/test/cargo/modules.test.ts",
      ]);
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

    it("reaches a build through the crates it builds", async () => {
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
          "patterns/system/harness-requests/main.tsx",
          "patterns/system/proposals/main.tsx",
          "runtime/core/Cargo.lock",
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
      expect(checks).toContain("compare-row-plans");
      expect(checks).toContain("check-system-patterns");
      // A pattern's own change leaves the compiler as it is.
      expect(reached("cargo-checks", "patterns/apps/topics/main.ts"))
        .not.toContain("compare-row-plans");
      expect(reached("cargo-checks", "base/pattern-language/src/dom.d.ts"))
        .toContain("compare-row-plans");
      // The server embeds its own patterns and saves them at its start.
      for (
        const file of [
          "patterns/system/home/model.ts",
          "runtime/core/server/src/directory/source.rs",
          "runtime/core/server/src/directory/system/publication.rs",
          "runtime/core/compiler/src/lib.rs",
        ]
      ) {
        expect(reached("cargo-checks", file)).toContain(
          "check-system-patterns",
        );
      }
      for (
        const file of [
          "patterns/apps/topics/main.ts",
          "runtime/core/server/src/lib.rs",
        ]
      ) {
        expect(reached("cargo-checks", file)).not.toContain(
          "check-system-patterns",
        );
      }
      expect(reached("cargo-checks", "tasks/test-topology/cargo.ts"))
        .toContain("compare-row-plans");
      // A source file changes no lockfile, and a crate's manifest can.
      expect(checks).not.toContain("review-lockfile");
      expect(reached("cargo-checks", "runtime/core/oplib/Cargo.toml"))
        .toContain("review-lockfile");
    });

    it("makes a crate's integration tests mandatory where the crate or what they test changes", async () => {
      const cargo = (await loadCargoSuites(ROOT))
        .find((suite) => suite.id === "cargo")!;
      const program = (file: string) => `runtime/core/${file}`;
      const mutations = program("testgen/tests/mutations.rs");
      const reached = (file: string) =>
        cargo.unitsForChange!(new Set([program(file)]));
      // The mandatory tests of a pull request that changes `file` alone.
      const test = {
        k: "unit",
        s: "core",
        n: `${mutations}::t_verify_2_every_reason_has_a_mutation`,
      };
      const mandatory = (file: string) =>
        census(
          [cargo],
          {
            ...emptyManifest(DIALS, new Map()),
            entries: [{
              ...standIn(cargo, mutations, [], DIALS),
              test,
            }],
          },
          new Set([program(file)]),
          new Set(cargo.units),
          DIALS,
          new Map(),
        ).mandatory;
      for (
        const file of [
          "verify/src/plan.rs",
          "testgen/src/mutations.rs",
          "reference/src/lib.rs",
          "ir/src/plan/function.rs",
        ]
      ) {
        expect([file, mandatory(file).get(testIdentityKey(test))])
          .toEqual([file, "changed"]);
      }
      for (const file of ["server/src/lib.rs", "testgen/tests/plans.rs"]) {
        expect([file, mandatory(file).has(testIdentityKey(test))])
          .toEqual([file, false]);
      }
      expect(reached("testgen/README.md")).toEqual([]);

      const verify = ["compare", "static_derivations", "succession", "upgrade"]
        .map((name) => program(`verify/tests/${name}.rs`));
      expect(reached("verify/src/plan.rs")).toEqual(
        expect.arrayContaining(verify),
      );
      // One of them is built from a module of the reference interpreter.
      expect(reached("reference/src/plan_exec/mod.rs")).toContain(verify[1]);
      expect(reached("abi/tests/source.hex")).toContain(
        program("abi/tests/source.rs"),
      );
      // The score chooses among the tests of a crate that takes long.
      expect(reached("server/src/lib.rs")).toEqual([]);
    });

    it("reaches the test programs that read or start what is outside their crate", async () => {
      const suites = await loadCargoSuites(ROOT);
      const cargo = suites.find((suite) => suite.id === "cargo")!;
      const pairs = [
        ["base/pattern-language/src/dom.d.ts", "compiler/src/lib.rs"],
        ["base/pattern-language/src/unicode-data.json", "oplib/src/lib.rs"],
        ["docs/development/cf.md", "cf/src/main.rs"],
        ["patterns/apps/topics/board.ts", "server/tests/indexed_views.rs"],
        [
          "patterns/examples/counter/main.tsx",
          "workloads/src/bin/load_test/main.rs",
        ],
        ["patterns/system/home-protocols/main.tsx", "cf/tests/directory.rs"],
        ["patterns/system/home/main.tsx", "server/src/lib.rs"],
        ["runtime/core/abi/vectors/messages.json", "protocol/src/lib.rs"],
        ["runtime/core/abi/vectors/open.json", "identity/tests/identity.rs"],
        ["runtime/core/browser-support.json", "server/src/lib.rs"],
        ["runtime/core/cf/src/main.rs", "server/tests/verify23_contracts.rs"],
        ["runtime/core/wasm/src/lib.rs", "workloads/tests/production.rs"],
        [
          "runtime/harness-console/src/console.css",
          "harness/cf-harness/src/lib.rs",
        ],
      ];
      for (const [file, unit] of pairs) {
        const reached = cargo.stepsFrom!(new Set([file!]));
        expect([file, reached.has(`runtime/core/${unit}`)])
          .toEqual([file, true]);
      }
    });

    it("runs a crate's library by hand with the features that other crates turn on", async () => {
      const suites = await loadCargoSuites(ROOT);
      const cargo = suites.find((suite) => suite.id === "cargo")!;
      const [command] = cargo.byHand!(["runtime/core/ir/src/lib.rs"]);
      expect(command).toContain("commonfabric-core-ir/measure");
    });

    it("says how far a change is from the test programs of a crate and of the crates using it", async () => {
      const suites = await loadCargoSuites(ROOT);
      const steps = (id: string, file: string) =>
        suites.find((suite) => suite.id === id)!.stepsFrom!(new Set([file]));
      const server = steps("cargo", "runtime/core/server/src/lib.rs");
      const program = "runtime/core/server/tests/t_tgt_15.rs";
      expect(server.get(program)).toBe(1);
      expect(server.get("runtime/core/workloads/src/lib.rs")).toBe(2);
      expect(server.has("runtime/core/store/tests/store.rs")).toBe(false);
      expect(steps("cargo", program)).toEqual(new Map());
      // The server's tests start the harness, and the harness's test of the
      // Fabric provider starts `cf`.
      const harness = "runtime/core/harness/cf-harness";
      expect(steps("cargo", `${harness}/src/lib.rs`).has(program)).toBe(true);
      expect(
        steps("cargo-ignored", "runtime/core/cf/src/main.rs")
          .get(`${harness}/tests/fabric.rs`),
      ).toBe(2);
    });

    it("reaches the lints through what they read and the formatting through nothing", async () => {
      const checks = (await loadCargoSuites(ROOT))
        .find(({ id }) => id === "cargo-checks")!;
      const reached = (file: string) =>
        checks.unitsForChange!(new Set([file]))
          .filter((name) => /^cargo-(fmt|clippy)/.test(name)).sort();
      const workspace = ["cargo-clippy", "cargo-clippy-wasm"];
      const every = [
        "cargo-clippy",
        "cargo-clippy-abi-wasm",
        "cargo-clippy-wasm",
      ];
      // The ABI is built from the kernel, and not from the server.
      expect(reached("runtime/core/kernel/src/lib.rs")).toEqual(every);
      expect(reached("runtime/core/server/src/lib.rs")).toEqual(workspace);
      expect(reached("runtime/core/server/tests/new.rs")).toEqual(workspace);
      expect(reached("runtime/core/server/Cargo.toml")).toEqual(workspace);
      expect(reached("runtime/core/Cargo.toml")).toEqual(every);
      expect(reached("runtime/core/Cargo.lock")).toEqual(every);
      expect(reached("runtime/core/rust-toolchain.toml")).toEqual(every);
      expect(reached("runtime/core/README.md")).toEqual([]);
      expect(reached("runtime/client/src/index.ts")).toEqual([]);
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
