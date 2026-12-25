import {
  parseSkipList,
  SKIP_LIST_VARIABLE,
} from "@commonfabric/test-support/records";
import { removeDirectory } from "@commonfabric/test-support/remove-directory";
import { describe, it } from "@commonfabric/test-support/test";
import { expect } from "@std/expect";
import * as path from "@std/path";
import { parsePlan } from "./plan.ts";
import { cargoSuite, type CargoSuiteOptions } from "./suite.ts";
import type { CargoTarget } from "./targets.ts";

const LIB = "core/sums/src/lib.rs";
const WHOLE = "core/sums/tests/figures.rs";
const OTHER = "core/other/src/lib.rs";

/** A target of the package `name` in `core/`, rooted at `unit`. */
function target(
  unit: string,
  overrides: Partial<CargoTarget> = {},
): CargoTarget {
  return {
    unit,
    package: unit.split("/")[1]!,
    kind: "lib",
    name: unit.split("/")[1]!,
    requiredFeatures: [],
    packageFeatures: {},
    memberFeatures: [],
    harness: true,
    modules: new Map([
      ["", [unit]],
      ["extra", [unit.replace("lib.rs", "extra.rs")]],
    ]),
    tested: [unit],
    sources: [unit, unit.replace("lib.rs", "extra.rs")],
    ...overrides,
  };
}

/** A suite over three targets, one of which runs whole. */
function suiteOf(options: Partial<CargoSuiteOptions> = {}) {
  return cargoSuite({
    id: "core",
    needs: ["cargo"],
    workspace: "core",
    targets: [
      target(LIB),
      target(WHOLE, { kind: "test", name: "figures", harness: false }),
      target(OTHER),
    ],
    records: { kind: "unit", scope: "core" },
    cargoArgs: ["--locked"],
    env: { CARGO_PROFILE_DEV_DEBUG: "0" },
    measured: [{
      member: "core/sums",
      reachedBy: ["core/sums/"],
      units: [LIB],
    }],
    ...options,
  });
}

describe("cargoSuite()", () => {
  it("returns a suite whose units are its targets' roots", () => {
    const suite = suiteOf();
    expect(suite.units).toEqual([LIB, WHOLE, OTHER]);
    expect(suite.whole).toEqual([WHOLE]);
    expect(suite.sourcesOf?.(LIB)).toEqual([LIB, "core/sums/src/extra.rs"]);
    expect(suite.sourcesOf?.("core/none.rs")).toEqual([]);
  });

  it("returns the commands that run its units by hand", () => {
    const program = "core/other/src/main.rs";
    const suite = suiteOf({
      targets: [
        target(LIB),
        target(WHOLE, { kind: "test", name: "figures" }),
        target(OTHER),
        target(program, {
          kind: "bin",
          requiredFeatures: ["tooling"],
          packageFeatures: { tooling: [], default: ["tooling"] },
        }),
      ],
      builds: [{ bins: ["helper"], for: [WHOLE] }],
      prepares: [{ command: ["prepare", "fixtures"], for: [WHOLE] }],
    });
    const cargo = "(cd core && CARGO_PROFILE_DEV_DEBUG=0 cargo";
    expect(suite.byHand!([LIB, OTHER, program])).toEqual([
      `${cargo} test --locked --no-fail-fast -p sums -p other --lib)`,
      `${cargo} test --locked --no-fail-fast -p other --bin other --features other/tooling)`,
    ]);
    expect(suite.byHand!([WHOLE])).toEqual([
      "CARGO_PROFILE_DEV_DEBUG=0 prepare fixtures",
      `${cargo} build --locked --workspace --bin helper)`,
      `${cargo} test --locked --no-fail-fast --workspace --test figures)`,
    ]);
    const ignored = suiteOf({ ignored: "only", targets: [target(LIB)] });
    expect(ignored.byHand!([LIB])).toEqual([
      `${cargo} test --locked --no-fail-fast -p sums --lib -- --ignored)`,
    ]);
  });

  it("returns how far a change is from each target through its crate and what its batch builds", () => {
    const changed = new Set(["core/sums/src/lib.rs"]);
    expect(suiteOf().stepsFrom?.(changed)).toEqual(new Map());
    const steps = (
      reached: Record<string, number>,
      units: Record<string, number> = {},
    ) =>
      suiteOf({
        builds: [{ bins: ["till"], packages: ["till"], for: [WHOLE] }],
        reach: (files) => {
          expect(files).toBe(changed);
          return {
            crates: new Map(Object.entries(reached)),
            units: new Map(Object.entries(units)),
          };
        },
      }).stepsFrom?.(changed);
    expect(steps({ sums: 1 })).toEqual(new Map([[LIB, 1], [WHOLE, 1]]));
    expect(steps({ till: 1 })).toEqual(new Map([[WHOLE, 2]]));
    expect(steps({ sums: 4, till: 2 })).toEqual(
      new Map([[LIB, 4], [WHOLE, 3]]),
    );
    expect(steps({ sums: 2 }, { [WHOLE]: 1, [LIB]: 3 })).toEqual(
      new Map([[LIB, 2], [WHOLE, 1]]),
    );
  });

  it("says a test is written in the files of the nearest module enclosing it that has a file", () => {
    const suite = suiteOf();
    const at = (n: string) =>
      suite.filesOfTest?.(LIB, { k: "unit", s: "core", n });
    const extra = ["core/sums/src/extra.rs"];
    expect(at(`${LIB}::extra::tests::adds`)).toEqual(extra);
    expect(at(`${LIB}::extra::adds`)).toEqual(extra);
    expect(at(`${LIB}::tests::adds`)).toEqual([LIB]);
    expect(at(`${LIB}::adds`)).toEqual([LIB]);
    expect(at(`${LIB}::constructor::adds`)).toEqual([LIB]);
    const rootless = cargoSuite({
      id: "core",
      needs: ["cargo"],
      workspace: "core",
      targets: [target(LIB, { modules: new Map() })],
      records: { kind: "unit", scope: "core" },
    });
    expect(() =>
      rootless.filesOfTest?.(LIB, { k: "unit", s: "core", n: `${LIB}::adds` })
    ).toThrow(`the target ${LIB} has no root module`);
    expect(() =>
      suite.filesOfTest?.("core/none.rs", { k: "unit", s: "core", n: "a" })
    )
      .toThrow("holds no unit core/none.rs");
  });

  it("maps a change onto the units it is told the change reaches", () => {
    const suite = suiteOf({
      reachedBy: new Map([[WHOLE, ["core/sums/", "!core/sums/tests/*.rs"]]]),
    });
    const mapped = (file: string) => suite.unitsForChange?.(new Set([file]));
    expect(mapped("core/sums/src/extra.rs")).toEqual([WHOLE]);
    expect(mapped("core/sums/tests/other.rs")).toEqual([]);
    expect(mapped("core/other/src/lib.rs")).toEqual([]);
    expect(suiteOf().unitsForChange?.(new Set([LIB]))).toEqual([]);
    expect(() => suiteOf({ reachedBy: new Map([["core/gone.rs", ["core/"]]]) }))
      .toThrow("says what reaches core/gone.rs, which it does not run");
  });

  it("says which of a target's files hold a test", () => {
    expect(suiteOf().filesHoldingTests?.(LIB)).toEqual([LIB]);
  });

  it("says a target run whole is written in all its files", () => {
    const support = "core/sums/tests/support/mod.rs";
    const suite = cargoSuite({
      id: "core",
      needs: ["cargo"],
      workspace: "core",
      targets: [target(WHOLE, {
        kind: "test",
        name: "figures",
        harness: false,
        modules: new Map([["", [WHOLE]], ["support", [support]]]),
        sources: [WHOLE, support],
      })],
      records: { kind: "unit", scope: "core" },
    });
    expect(suite.filesOfTest?.(WHOLE, { k: "unit", s: "core", n: WHOLE }))
      .toEqual([WHOLE, support]);
  });

  it("locates its own records by the file they name", () => {
    const suite = suiteOf({ variant: "faults" });
    const test = { k: "unit", s: "core", n: `${LIB}::tests::adds` };
    expect(suite.locate({ test: { ...test, v: "faults" }, file: LIB }))
      .toEqual({ level: "unit", unit: LIB });
    expect(suite.locate({ test, file: LIB })).toBeUndefined();
    expect(suite.locate({ test: { ...test, v: "faults" }, file: "a.rs" }))
      .toBeUndefined();
    expect(suite.locate({ test: { ...test, v: "faults", s: "other" } }))
      .toBeUndefined();
  });

  it("throws for two targets rooted at one file", () => {
    expect(() =>
      cargoSuite({
        id: "core",
        needs: [],
        workspace: "core",
        targets: [target(LIB), target(LIB, { kind: "bin" })],
        records: { kind: "unit", scope: "core" },
      })
    ).toThrow(`two targets rooted at ${LIB}`);
  });

  it("throws for a target needing a feature Cargo would leave off", () => {
    const needs = target(LIB, {
      requiredFeatures: ["search", "extra", "serde/std"],
      packageFeatures: {
        default: ["search"],
        search: [],
        fast: ["extra"],
        extra: [],
      },
    });
    expect(() => suiteOf({ targets: [needs] })).toThrow(
      `holds ${LIB}, which Cargo builds only with the features extra turned on`,
    );
    expect(suiteOf({ targets: [needs], features: ["sums/fast"] }).units)
      .toEqual([LIB]);
    expect(suiteOf({ targets: [needs], features: ["fast", "other/x"] }).units)
      .toEqual([LIB]);
    expect(() =>
      suiteOf({
        targets: [needs],
        features: ["fast"],
        cargoArgs: ["--locked", "--no-default-features"],
      })
    ).toThrow("only with the features search turned on");
  });

  it("throws for a build or a preparation for a unit it does not hold", () => {
    expect(() =>
      suiteOf({ builds: [{ bins: ["tools"], for: ["core/gone.rs"] }] })
    ).toThrow("prepares for core/gone.rs, which it does not run");
    expect(() =>
      suiteOf({ prepares: [{ command: ["true"], for: ["core/gone.rs"] }] })
    ).toThrow("prepares for core/gone.rs, which it does not run");
  });

  it("throws for a target without Rust's harness in a suite of ignored tests", () => {
    expect(() => suiteOf({ ignored: "only" })).toThrow(
      `${WHOLE} runs without Rust's test harness`,
    );
  });

  describe("command()", () => {
    it("plans exactly the batch's targets, the members it measures and what it skips", async () => {
      const work = await Deno.makeTempDir();
      try {
        const [invocation, ...rest] = await suiteOf({ jobs: 3 }).command(
          [{ unit: LIB, skip: [`${LIB}::tests::slow`] }, {
            unit: WHOLE,
            skip: [],
          }],
          {
            root: "/repository",
            outputDir: work,
            spoolDir: path.join(work, "spool"),
            coverageDir: "/coverage",
          },
        );
        expect(rest).toEqual([]);
        const planFile = invocation!.command.at(-1)!;
        expect(parsePlan(await Deno.readTextFile(planFile))).toEqual({
          root: "/repository",
          workspace: "/repository/core",
          cargoArgs: ["--locked"],
          features: [],
          env: { CARGO_PROFILE_DEV_DEBUG: "0" },
          builds: [],
          prepares: [],
          ignored: "skip",
          targets: [
            {
              unit: LIB,
              package: "sums",
              kind: "lib",
              name: "sums",
              harness: true,
            },
            {
              unit: WHOLE,
              package: "sums",
              kind: "test",
              name: "figures",
              harness: false,
            },
          ],
          coverage: [{ directory: "/coverage/core__sums", units: [LIB] }],
          jobs: 3,
        });
        expect(invocation!.results).toEqual({
          kind: "unit",
          scope: "core",
          qualifiedByFile: true,
        });
        const skipList = invocation!.env?.[SKIP_LIST_VARIABLE];
        expect(parseSkipList(await Deno.readTextFile(skipList!))).toEqual({
          [LIB]: ["tests::slow"],
        });
        expect(invocation!.env?.CARGO_PROFILE_DEV_DEBUG).toBe("0");
      } finally {
        await removeDirectory(work);
      }
    });

    it("plans the suite's builds and the ignored tests it asks for", async () => {
      const work = await Deno.makeTempDir();
      try {
        const suite = suiteOf({
          targets: [target(LIB), target(OTHER)],
          builds: [
            { bins: ["helper"], for: [OTHER] },
            { bins: ["other"], for: [LIB] },
          ],
          prepares: [
            { command: ["deno", "run", "fixtures.ts"], for: [OTHER, LIB] },
            { command: ["deno", "run", "unused.ts"], for: [LIB] },
          ],
          ignored: "only",
        });
        const [invocation] = await suite.command([{ unit: OTHER, skip: [] }], {
          root: "/repository",
          outputDir: work,
          spoolDir: path.join(work, "spool"),
        });
        const plan = parsePlan(
          await Deno.readTextFile(invocation!.command.at(-1)!),
        );
        expect(plan.builds).toEqual([
          { bins: ["helper"], units: [OTHER] },
        ]);
        expect(plan.prepares).toEqual([
          { program: "deno", args: ["run", "fixtures.ts"] },
        ]);
        expect(plan.ignored).toBe("only");
      } finally {
        await removeDirectory(work);
      }
    });

    it("writes no skip list for a target it runs whole", async () => {
      const work = await Deno.makeTempDir();
      try {
        const [invocation] = await suiteOf().command(
          [{ unit: WHOLE, skip: ["a name no unit holds"] }],
          {
            root: "/repository",
            outputDir: work,
            spoolDir: path.join(work, "spool"),
          },
        );
        expect(invocation!.env?.[SKIP_LIST_VARIABLE]).toBeUndefined();
      } finally {
        await removeDirectory(work);
      }
    });

    it("measures nothing in a batch that measures none of its members", async () => {
      const work = await Deno.makeTempDir();
      try {
        const [invocation] = await suiteOf().command(
          [{ unit: LIB, skip: [] }, { unit: OTHER, skip: [] }],
          {
            root: "/repository",
            outputDir: work,
            spoolDir: path.join(work, "spool"),
            coverageDir: "/coverage",
            measuredMembers: new Set(["core/other"]),
          },
        );
        const plan = parsePlan(
          await Deno.readTextFile(invocation!.command.at(-1)!),
        );
        expect(plan.coverage).toEqual([]);
        expect(invocation!.env?.[SKIP_LIST_VARIABLE]).toBeUndefined();
      } finally {
        await removeDirectory(work);
      }
    });

    it("returns no command for no units, and throws for one it does not hold", async () => {
      const context = {
        root: "/repository",
        outputDir: "/nowhere",
        spoolDir: "/nowhere",
      };
      expect(await suiteOf().command([], context)).toEqual([]);
      await expect(
        suiteOf().command([{ unit: "core/none.rs", skip: [] }], context),
      ).rejects.toThrow("holds no unit core/none.rs");
    });
  });
});
