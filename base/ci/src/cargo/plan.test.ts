import { describe, it } from "@commonfabric/test-support/test";
import { expect } from "@std/expect";
import { type CargoPlan, parsePlan } from "./plan.ts";

const PLAN: CargoPlan = {
  root: "/repository",
  workspace: "/repository/runtime/core",
  packages: ["sums"],
  cargoArgs: ["--locked"],
  features: ["search"],
  env: { CARGO_PROFILE_DEV_DEBUG: "0" },
  builds: [{
    args: ["-p", "tools", "--bin", "helper"],
    units: ["runtime/core/sums/src/lib.rs"],
  }],
  prepares: [{ program: "deno", args: ["run", "fixtures.ts"] }],
  ignored: "skip",
  targets: [{
    unit: "runtime/core/sums/src/lib.rs",
    package: "sums",
    kind: "lib",
    name: "sums",
    harness: true,
  }],
  coverage: [{
    directory: "/coverage/runtime__core__sums",
    units: ["runtime/core/sums/src/lib.rs"],
  }],
  jobs: 4,
};

describe("parsePlan()", () => {
  it("returns the plan a suite wrote", () => {
    expect(parsePlan(JSON.stringify(PLAN))).toEqual(PLAN);
  });

  it("throws for a plan missing what a batch needs", () => {
    const { jobs: _, ...partial } = PLAN;
    expect(() => parsePlan(JSON.stringify(partial))).toThrow(
      "not one the driver can run",
    );
    expect(() => parsePlan(JSON.stringify({ ...PLAN, jobs: 0 }))).toThrow(
      "not one the driver can run",
    );
    expect(() => parsePlan(JSON.stringify({ ...PLAN, prepares: [["deno"]] })))
      .toThrow("has a preparation it does not describe");
    expect(() => parsePlan(JSON.stringify({ ...PLAN, builds: [["-p"]] })))
      .toThrow("has a build step it does not describe");
  });

  it("throws for a target, a member or a variable it cannot read", () => {
    expect(() =>
      parsePlan(JSON.stringify({
        ...PLAN,
        targets: [{ ...PLAN.targets[0], kind: "doctest" }],
      }))
    ).toThrow("names a target it does not describe");
    expect(() =>
      parsePlan(JSON.stringify({ ...PLAN, coverage: [{ units: [] }] }))
    ).toThrow("measures a member it does not name");
    expect(() => parsePlan(JSON.stringify({ ...PLAN, env: { DEBUG: 0 } })))
      .toThrow("gives `DEBUG` no string value");
  });
});
