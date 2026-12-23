import { removeDirectory } from "@commonfabric/test-support/remove-directory";
import { describe, it } from "@commonfabric/test-support/test";
import { expect } from "@std/expect";
import * as path from "@std/path";
import {
  cargoCrates,
  type CargoTarget,
  cargoTargets,
  featuresOff,
} from "./targets.ts";

/** A repository holding `files`, each a path relative to it and its text. */
async function repository(files: Record<string, string>): Promise<string> {
  const root = await Deno.realPath(await Deno.makeTempDir());
  for (const [file, text] of Object.entries(files)) {
    await Deno.mkdir(path.dirname(path.join(root, file)), {
      recursive: true,
    });
    await Deno.writeTextFile(path.join(root, file), text);
  }
  return root;
}

describe("cargoCrates()", () => {
  it("returns each crate with the crates of the workspace it depends on", async () => {
    const root = await repository({
      "core/Cargo.toml": '[workspace]\nmembers = ["kit", "util", "base"]\n',
      "core/kit/Cargo.toml": [
        "[package]",
        'name = "kit"',
        'edition = "2024"',
        "[dependencies]",
        'util = { path = "../util" }',
        'serde = "1"',
        "[dev-dependencies]",
        'util = { path = "../util" }',
        "[target.'cfg(unix)'.dependencies]",
        'base = { path = "../base" }',
      ].join("\n"),
      "core/kit/src/lib.rs": "",
      "core/util/Cargo.toml": '[package]\nname = "util"\nedition = "2024"\n',
      "core/util/src/lib.rs": "",
      "core/base/Cargo.toml": '[package]\nname = "base"\nedition = "2024"\n',
      "core/base/src/lib.rs": "",
    });
    try {
      expect(await cargoCrates(root, "core")).toEqual([
        {
          package: "kit",
          directory: "core/kit",
          dependsOn: ["core/base", "core/util"],
        },
        { package: "util", directory: "core/util", dependsOn: [] },
        { package: "base", directory: "core/base", dependsOn: [] },
      ]);
    } finally {
      await removeDirectory(root);
    }
  });
});

describe("cargoTargets()", () => {
  it("returns the targets `cargo test` runs, with what reaches each", async () => {
    const root = await repository({
      "core/Cargo.toml": '[workspace]\nmembers = ["kit"]\n',
      "core/kit/Cargo.toml": [
        "[package]",
        'name = "kit"',
        'edition = "2021"',
        "",
        "[features]",
        'default = ["fast"]',
        "fast = []",
        "",
        "[[test]]",
        'name = "figures"',
        "harness = false",
        'required-features = ["fast"]',
        "",
        "[[example]]",
        'name = "tour"',
      ].join("\n"),
      "core/kit/src/lib.rs": "mod inner;\n",
      "core/kit/src/inner.rs": "#[test]\nfn adds() {}\n",
      "core/kit/src/unused.rs": "",
      "core/kit/src/notes.md": "",
      "core/kit/src/main.rs": "",
      "core/kit/src/target/built.rs": "",
      "core/kit/tests/wire.rs": "mod support;\n",
      "core/kit/tests/figures.rs": "",
      "core/kit/tests/support/mod.rs": "",
      "core/kit/examples/tour.rs": "",
    });
    try {
      const targets = await cargoTargets(root, "core");
      expect(
        targets.map(({ unit, kind, name, harness, requiredFeatures }) => ({
          unit,
          kind,
          name,
          harness,
          requiredFeatures,
        })),
      ).toEqual([
        {
          unit: "core/kit/src/lib.rs",
          kind: "lib",
          name: "kit",
          harness: true,
          requiredFeatures: [],
        },
        {
          unit: "core/kit/src/main.rs",
          kind: "bin",
          name: "kit",
          harness: true,
          requiredFeatures: [],
        },
        {
          unit: "core/kit/tests/figures.rs",
          kind: "test",
          name: "figures",
          harness: false,
          requiredFeatures: ["fast"],
        },
        {
          unit: "core/kit/tests/wire.rs",
          kind: "test",
          name: "wire",
          harness: true,
          requiredFeatures: [],
        },
      ]);
      // The library's modules reach it, and neither a root of another
      // target, nor a file no module is written in, nor what a build writes
      // does.
      expect(targets[0]!.modules).toEqual(
        new Map([
          ["", ["core/kit/src/lib.rs"]],
          ["inner", ["core/kit/src/inner.rs"]],
        ]),
      );
      expect(targets[0]!.tested).toEqual(["core/kit/src/inner.rs"]);
      expect(targets[0]!.sources).toEqual([
        "core/kit/src/inner.rs",
        "core/kit/src/lib.rs",
      ]);
      expect(targets[3]!.sources).toEqual([
        "core/kit/tests/support/mod.rs",
        "core/kit/tests/wire.rs",
      ]);
      expect(targets[0]!.package).toBe("kit");
      expect(targets[0]!.packageFeatures).toEqual({
        default: ["fast"],
        fast: [],
      });
    } finally {
      await removeDirectory(root);
    }
  });

  it("throws for a target outside the repository", async () => {
    const root = await repository({});
    const outside = `${root}-outside`;
    await Deno.mkdir(path.join(outside, "kit/src"), { recursive: true });
    await Deno.writeTextFile(
      path.join(outside, "Cargo.toml"),
      '[workspace]\nmembers = ["kit"]\n',
    );
    await Deno.writeTextFile(
      path.join(outside, "kit/Cargo.toml"),
      '[package]\nname = "kit"\nedition = "2024"\n',
    );
    await Deno.writeTextFile(path.join(outside, "kit/src/lib.rs"), "");
    try {
      await expect(cargoTargets(root, path.relative(root, outside))).rejects
        .toThrow("is outside the repository");
    } finally {
      await removeDirectory(outside);
      await removeDirectory(root);
    }
  });
});

describe("featuresOff()", () => {
  const target: CargoTarget = {
    unit: "core/kit/tests/search.rs",
    package: "kit",
    kind: "test",
    name: "search",
    requiredFeatures: ["search", "fast", "serde/std"],
    packageFeatures: {
      default: ["search"],
      search: [],
      full: ["fast", "dep:serde"],
      fast: [],
    },
    memberFeatures: [],
    harness: true,
    modules: new Map(),
    tested: [],
    sources: [],
  };

  it("returns the required features neither the defaults nor the suite turn on", () => {
    expect(featuresOff(target, [])).toEqual(["fast"]);
    expect(featuresOff(target, ["other/fast"])).toEqual(["fast"]);
  });

  it("returns none where a feature the suite names turns the rest on", () => {
    expect(featuresOff(target, ["full"])).toEqual([]);
    expect(featuresOff(target, ["kit/fast"])).toEqual([]);
  });

  it("returns none where every feature is on, or a dependency's turns on its own", () => {
    expect(featuresOff(target, [], ["--all-features"])).toEqual([]);
    const optional: CargoTarget = {
      ...target,
      requiredFeatures: ["serde", "tokio"],
      packageFeatures: {
        fast: ["serde/std", "tokio?/rt"],
        serde: ["dep:serde"],
        tokio: ["dep:tokio"],
      },
    };
    expect(featuresOff(optional, ["fast"])).toEqual(["tokio"]);
  });

  it("returns what is off whatever a feature is called", () => {
    expect(featuresOff(target, ["toString", "__proto__"])).toEqual(["fast"]);
  });

  it("leaves the defaults off where the suite's arguments say so", () => {
    expect(featuresOff(target, ["fast"], ["--no-default-features"])).toEqual([
      "search",
    ]);
  });

  it("returns what is off where another member turns on only what is on", () => {
    expect(featuresOff({ ...target, memberFeatures: ["default"] }, []))
      .toEqual(["fast"]);
  });

  it("throws where another member can turn on what is off", () => {
    expect(() => featuresOff({ ...target, memberFeatures: ["full"] }, []))
      .toThrow(
        "core/kit/tests/search.rs requires fast, which another member of its " +
          "workspace can turn on",
      );
    expect(() =>
      featuresOff(
        { ...target, memberFeatures: ["default"] },
        ["fast"],
        ["--no-default-features"],
      )
    ).toThrow("requires search, which another member");
  });
});
