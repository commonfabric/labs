import { expect } from "@std/expect";
import { serverExecutionCiLane } from "../server-execution-ci.ts";
import { loadBinarySuites } from "./binaries.ts";
import type { Suite } from "@commonfabric/ci/suite";
import { describe, it } from "@commonfabric/test-support/test";

const suites = loadBinarySuites();
const byId = (id: string): Suite => suites.find((s) => s.id === id)!;

describe("the binary build suites", () => {
  it("makes one unit of each shipped binary", () => {
    expect(byId("binaries").units).toEqual([
      "toolshed",
      "cf",
    ]);
  });

  it("gives the server-execution shell its own history", () => {
    // The same build under a different compile-time define, which is
    // what a variant is. One configuration's record must never stand in
    // for the other's.
    const oppositeLane = serverExecutionCiLane("opposite");
    const opposite = byId("binaries-opposite");
    expect(opposite.variant).toBe(oppositeLane.recordVariant);
    expect(opposite.units).toEqual(["toolshed"]);
    expect(
      opposite.locate({
        test: { k: "gate", s: "repo", n: "build-binary toolshed" },
      }),
    ).toBeUndefined();
    expect(
      opposite.locate({
        test: {
          k: "gate",
          s: "repo",
          n: "build-binary toolshed",
          v: oppositeLane.recordVariant,
        },
      }),
    ).toEqual({ level: "unit", unit: "toolshed" });
  });

  it("forces no build, leaving the score to choose", () => {
    // A binary the store has never seen is unknown and therefore runs
    // once. After that a build earns its place the way every other test
    // does, and a compile that breaks on `main` is what lifts it.
    for (const suite of suites) {
      expect([suite.id, suite.unitsForChange]).toEqual([suite.id, undefined]);
    }
  });

  it("runs each binary as its own invocation", () => {
    // A build that fails takes its own identity down and leaves the
    // others to report for themselves.
    const invocations = byId("binaries").command(
      [{ unit: "cf", skip: [] }, { unit: "toolshed", skip: [] }],
      { root: "/repo", outputDir: "/out", spoolDir: "/spool" },
    );
    return invocations.then((made) => {
      expect(made.map((invocation) => invocation.exitStatus)).toEqual([
        { k: "gate", s: "repo", n: "build-binary cf" },
        { k: "gate", s: "repo", n: "build-binary toolshed" },
      ]);
      expect(made[0]!.command.slice(1)).toEqual([
        "task",
        "build-binaries",
        "cf",
      ]);
    });
  });

  it("builds a lane's binary on the compiler-input fingerprint", () => {
    // The corpus compile a shipped build pays for would take this build
    // past the bound a lane is packed to; the compiler-input fingerprint
    // keeps it inside.
    return byId("binaries").command(
      [{ unit: "cf", skip: [] }],
      { root: "/repo", outputDir: "/out", spoolDir: "/spool" },
    ).then((made) => {
      expect(made[0]!.env?.CF_COMPILE_CACHE_VERSION).toBe("inputs");
    });
  });

  it("builds the server-execution shell with the define set", () => {
    const opposite = serverExecutionCiLane("opposite");
    return byId("binaries-opposite").command(
      [{ unit: "toolshed", skip: [] }],
      { root: "/repo", outputDir: "/out", spoolDir: "/spool" },
    ).then((made) => {
      expect(made[0]!.env?.EXPERIMENTAL_SERVER_EXECUTION).toBe(
        String(opposite.enabled),
      );
      expect(made[0]!.env).toMatchObject(opposite.environment);
    });
  });
});
