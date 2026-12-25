import { describe, it } from "@commonfabric/test-support/test";
import { expect } from "@std/expect";
import { crateReach } from "./reach.ts";
import type { CargoTarget } from "./targets.ts";

/** A target of `package` written in `sources`. */
function target(
  name: string,
  kind: CargoTarget["kind"],
  sources: readonly string[],
): CargoTarget {
  return {
    unit: sources[0]!,
    package: name,
    kind,
    name,
    requiredFeatures: [],
    packageFeatures: {},
    memberFeatures: [],
    harness: true,
    modules: new Map([["", sources]]),
    tested: sources,
    sources,
  };
}

describe("crateReach()", () => {
  // `shop` uses `oven`, and `oven` uses `flour`. `oven` and `shop` use each
  // other, as crates do that use one another in their tests. `oven/timer` lies
  // inside `oven`, and nothing uses it.

  const asked: string[] = [];
  const reach = crateReach({
    workspace: "core",
    crates: [
      { package: "flour", directory: "core/flour", dependsOn: [] },
      {
        package: "oven",
        directory: "core/oven",
        dependsOn: ["core/flour", "core/shop"],
      },
      { package: "timer", directory: "core/oven/timer", dependsOn: [] },
      { package: "shop", directory: "core/shop", dependsOn: ["core/oven"] },
      { package: "till", directory: "core/till", dependsOn: [] },
      { package: "van", directory: "core/van", dependsOn: [] },
      { package: "pump", directory: "core/pump", dependsOn: [] },
    ],
    targets: [
      target("oven", "lib", ["core/oven/src/lib.rs", "core/oven/src/heat.rs"]),
      target("oven", "test", [
        "core/oven/tests/bakes.rs",
        "core/oven/tests/support/mod.rs",
        "core/oven/src/heat.rs",
      ]),
      target("van", "test", ["core/van/tests/drives.rs", "core/road.rs"]),
      target("van", "lib", ["core/van/src/lib.rs", "core/wheel.rs"]),
    ],
    // The till reads its coins and builds the timer. A test of the van reads a
    // map and builds the till. No test is built from the oven's example. Two
    // files outside every crate read a sign and a tire, for the test of the van
    // and for its library, which also builds the pump.
    reads: (changed) => {
      asked.push([...changed].join());
      return new Map([
        ["core/road.rs", { paths: ["signs/stop.txt"], packages: [] }],
        ["core/wheel.rs", { paths: ["tires/"], packages: ["pump"] }],
        ["core/till/src/lib.rs", {
          paths: ["money/coins/"],
          packages: ["timer"],
        }],
        ["core/oven/examples/cake.rs", {
          paths: ["recipes/cake.txt"],
          packages: [],
        }],
        ["core/van/tests/drives.rs", {
          paths: ["core/flour/map.json", "core/road.rs"],
          packages: ["till"],
        }],
      ]);
    },
  });
  const steps = (...changed: string[]) =>
    Object.fromEntries(reach(new Set(changed)).crates);
  const units = (...changed: string[]) =>
    Object.fromEntries(reach(new Set(changed)).units);

  it("returns the crate holding a file, and each crate using it further out", () => {
    expect(steps("core/flour/src/lib.rs")).toEqual({
      flour: 1,
      oven: 2,
      shop: 3,
    });
    expect(steps("core/oven/src/lib.rs")).toEqual({ oven: 1, shop: 2 });
    expect(steps("recipes/cake.txt")).toEqual({});
  });

  it("returns the nearest distance where a change reaches a crate twice", () => {
    expect(steps("core/flour/src/lib.rs", "core/shop/src/lib.rs")).toEqual({
      flour: 1,
      shop: 1,
      oven: 2,
    });
  });

  it("returns the inner crate where one lies inside another", () => {
    expect(steps("core/oven/timer/src/lib.rs")).toEqual({ timer: 1, till: 2 });
  });

  it("returns no crate for a file that only a test program is written in", () => {
    expect(steps("core/oven/tests/bakes.rs", "core/oven/tests/support/mod.rs"))
      .toEqual({});
  });

  it("returns the crate for a file its library and a test program share", () => {
    expect(steps("core/oven/src/heat.rs")).toEqual({ oven: 1, shop: 2 });
  });

  it("returns the crate for a file no target declares", () => {
    expect(steps("core/oven/tests/fixtures/loaf.json"))
      .toEqual({ oven: 1, shop: 2 });
  });

  it("returns only the crate itself for its README", () => {
    expect(steps("core/oven/README.md")).toEqual({ oven: 1 });
  });

  it("returns the crate whose build reads a file outside it", () => {
    expect(steps("money/coins/one.json")).toEqual({ till: 1 });
    expect(steps("money/notes.json")).toEqual({});
  });

  it("returns the target alone for what only a test program reads or starts", () => {
    const drives = "core/van/tests/drives.rs";
    expect(units("core/flour/map.json")).toEqual({ [drives]: 1 });
    expect(steps("core/flour/map.json")).toEqual({
      flour: 1,
      oven: 2,
      shop: 3,
    });
    expect(units("core/till/src/lib.rs")).toEqual({ [drives]: 2 });
    expect(units("core/oven/timer/src/lib.rs")).toEqual({ [drives]: 3 });
    expect(steps("core/till/src/lib.rs")).toEqual({ till: 1 });
  });

  it("returns what is built from a file outside every crate for what it reads or starts", () => {
    const drives = "core/van/tests/drives.rs";
    expect([steps("signs/stop.txt"), units("signs/stop.txt")])
      .toEqual([{}, { [drives]: 1 }]);
    expect([steps("tires/winter.txt"), units("tires/winter.txt")])
      .toEqual([{ van: 1 }, {}]);
    expect(steps("core/pump/src/main.rs")).toEqual({ pump: 1, van: 2 });
  });

  it("asks once what the sources read for a change", () => {
    const changed = new Set(["money/coins/one.json"]);
    asked.length = 0;
    expect(reach(changed)).toEqual(reach(changed));
    expect(asked).toEqual(["money/coins/one.json"]);
  });

  it("returns no target for one of its own modules", () => {
    expect(units("core/road.rs")).toEqual({});
  });

  it("returns every crate for a file that decides how the workspace is built", () => {
    const all = {
      flour: 1,
      oven: 1,
      timer: 1,
      shop: 1,
      till: 1,
      van: 1,
      pump: 1,
    };
    asked.length = 0;
    for (
      const file of [
        "Cargo.toml",
        "Cargo.lock",
        "rust-toolchain.toml",
        ".cargo/config.toml",
      ]
    ) {
      expect([file, steps(`core/${file}`)]).toEqual([file, all]);
    }
    // The sources can then be in any state.
    expect(asked).toEqual([]);
    expect(steps("core/README.md")).toEqual({});

    const alone = { package: "flour", directory: "flour", dependsOn: [] };
    const atRoot = crateReach({ workspace: ".", crates: [alone], targets: [] });
    expect(Object.fromEntries(atRoot(new Set(["Cargo.lock"])).crates))
      .toEqual({ flour: 1 });
  });
});
