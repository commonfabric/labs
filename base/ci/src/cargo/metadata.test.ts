import { removeDirectory } from "@commonfabric/test-support/remove-directory";
import { describe, it } from "@commonfabric/test-support/test";
import { expect } from "@std/expect";
import * as path from "@std/path";
import type { Exec } from "../ci-capabilities.ts";
import { differences, main, metadataFacts } from "./metadata.ts";

/** A `cargo metadata` that prints `metadata`, and the calls it was given. */
function cargoPrinting(metadata: unknown): { calls: string[][]; exec: Exec } {
  const calls: string[][] = [];
  return {
    calls,
    exec: (command, args, options) => {
      calls.push([options?.cwd ?? "", command, ...args]);
      return Promise.resolve(JSON.stringify(metadata));
    },
  };
}

/** What `cargo metadata` prints of the workspace at `root`, of one member. */
function described(root: string, extra: Record<string, unknown> = {}) {
  return {
    packages: [{
      name: "kit",
      features: { fast: [] },
      dependencies: [],
      targets: [
        {
          name: "kit",
          kind: ["lib"],
          src_path: `${root}/kit/src/lib.rs`,
          test: true,
        },
        {
          name: "build-script-build",
          kind: ["custom-build"],
          src_path: `${root}/kit/build.rs`,
          test: false,
        },
        {
          name: "figures",
          kind: ["test"],
          src_path: `${root}/kit/tests/figures.rs`,
          test: true,
          "required-features": ["fast"],
        },
      ],
      ...extra,
    }],
  };
}

describe("metadata", () => {
  describe("main()", () => {
    it("returns zero where the manifests say what Cargo says", async () => {
      // Cargo is given the workspace with its symbolic links resolved, as
      // the manifests are read.
      const made = await Deno.makeTempDir();
      const root = await Deno.realPath(made);
      try {
        const kit = path.join(root, "kit");
        await Deno.writeTextFile(
          path.join(root, "Cargo.toml"),
          '[workspace]\nmembers = ["kit"]\n',
        );
        await Deno.mkdir(path.join(kit, "src"), { recursive: true });
        await Deno.mkdir(path.join(kit, "tests"));
        await Deno.writeTextFile(
          path.join(kit, "Cargo.toml"),
          '[package]\nname = "kit"\nedition = "2024"\n[features]\n' +
            'fast = []\n[[test]]\nname = "figures"\n' +
            'required-features = ["fast"]\n',
        );
        await Deno.writeTextFile(path.join(kit, "src/lib.rs"), "");
        await Deno.writeTextFile(path.join(kit, "tests/figures.rs"), "");
        const { calls, exec } = cargoPrinting(described(root));
        expect(await main([made], exec)).toBe(0);
        expect(calls).toEqual([[
          "",
          "cargo",
          "metadata",
          "--no-deps",
          "--format-version",
          "1",
          "--manifest-path",
          path.join(root, "Cargo.toml"),
        ]]);
        const other = cargoPrinting(
          described(root, { features: { fast: [], slow: [] } }),
        );
        expect(await main([root], other.exec)).toBe(1);
      } finally {
        await removeDirectory(root);
      }
    });

    it("throws for a usage it does not take", async () => {
      await expect(main([])).rejects.toThrow("usage: metadata.ts <workspace>");
    });

    it("exits with an error when run as a script without a workspace", async () => {
      const output = await new Deno.Command(Deno.execPath(), {
        args: ["run", "-A", "--frozen", "metadata.ts"],
        cwd: path.dirname(path.fromFileUrl(import.meta.url)),
        stdout: "null",
        stderr: "piped",
      }).output();
      expect(output.success).toBe(false);
      expect(new TextDecoder().decode(output.stderr)).toContain(
        "usage: metadata.ts <workspace>",
      );
    });
  });

  describe("differences()", () => {
    it("returns each line only one reading has, and each package only one has", () => {
      expect(differences(
        new Map([["a", new Set(["lib a", "test x"])], ["b", new Set()]]),
        new Map([["a", new Set(["lib a", "test y"])], ["c", new Set()]]),
      )).toEqual([
        "a: only Cargo says test y",
        "a: only the manifests say test x",
        "b: a package Cargo does not have",
        "c: a package the manifests leave out",
      ]);
      expect(differences(new Map(), new Map())).toEqual([]);
    });
  });

  describe("metadataFacts()", () => {
    it("returns each package's features, test targets and path dependencies as lines", async () => {
      const { exec } = cargoPrinting(described("/w", {
        dependencies: [
          {
            name: "util",
            rename: "tools",
            path: "/w/util",
            features: ["fast"],
            uses_default_features: false,
          },
          { name: "serde", features: [], uses_default_features: true },
        ],
      }));
      expect(await metadataFacts("/w", exec)).toEqual(
        new Map([[
          "kit",
          new Set([
            "feature fast = ",
            "depends on util, turning on fast",
            "lib kit at kit/src/lib.rs",
            "test figures at kit/tests/figures.rs, needing fast",
          ]),
        ]]),
      );
    });

    it("throws where Cargo prints what it cannot read", async () => {
      const unreadable: [unknown, string][] = [
        [{}, "no list of packages"],
        [{ packages: [{ name: "kit" }] }, "a package it did not describe"],
        [
          {
            packages: [{
              name: "kit",
              features: { fast: [1] },
              targets: [],
              dependencies: [],
            }],
          },
          "an unreadable feature",
        ],
        [
          {
            packages: [{
              name: "kit",
              features: {},
              targets: [{}],
              dependencies: [],
            }],
          },
          "a target it did not describe",
        ],
        [
          {
            packages: [{
              name: "kit",
              features: {},
              targets: [],
              dependencies: [3],
            }],
          },
          "an unreadable dependency",
        ],
        [
          {
            packages: [{
              name: "kit",
              features: {},
              dependencies: [],
              targets: [{
                name: "kit",
                kind: ["lib"],
                src_path: "/w/src/lib.rs",
                test: true,
                "required-features": [1],
              }],
            }],
          },
          "unreadable required features",
        ],
      ];
      for (const [metadata, message] of unreadable) {
        await expect(metadataFacts("/w", cargoPrinting(metadata).exec)).rejects
          .toThrow(message);
      }
    });
  });
});
