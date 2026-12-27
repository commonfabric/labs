import { removeDirectory } from "@commonfabric/test-support/remove-directory";
import { describe, it } from "@commonfabric/test-support/test";
import { expect } from "@std/expect";
import * as path from "@std/path";
import { sourceReads } from "./reads.ts";
import { cargoCrates, cargoTargets } from "./targets.ts";

/** Writes `files` below `root`, by their paths. */
async function write(root: string, files: Record<string, string>) {
  for (const [file, text] of Object.entries(files)) {
    const at = path.join(root, file);
    await Deno.mkdir(path.dirname(at), { recursive: true });
    await Deno.writeTextFile(at, text);
  }
}

const manifest = (name: string) =>
  `[package]\nname = "${name}"\nversion = "0.1.0"\nedition = "2024"\n`;

describe("sourceReads()", () => {
  it("returns the paths and programs outside a crate that its sources name", async () => {
    const root = await Deno.makeTempDir({ prefix: "source-reads-" });
    try {
      await write(root, {
        "core/Cargo.toml": '[workspace]\nmembers = ["oven", "shop"]\n',
        "core/oven/Cargo.toml": manifest("bakery-oven"),
        "core/oven/src/main.rs": "fn main() {}",
        "core/shop/Cargo.toml": manifest("bakery-shop"),
        "core/shop/src/lib.rs": `
          // A comment that names "../../prices.json" reads nothing.
          const PRICES: &str = include_str!("../../prices.json");
          const OWN: &str = include_str!("menu.txt");
          const GONE: &str = "../../gone.json";
          const PAGE: &str = "https://example.org/core/prices.json";
        `,
        "core/shop/src/menu.txt": "",
        "core/shop/tests/opens.rs": `
          fn starts() {
            build(["build", "--bin", "bakery-oven"]);
            read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../recipes/rye.txt"));
            read(root().join("recipes/sweet").join(name));
            read(format!("recipes/sour/{name}.txt"));
            read(root().join("recipes/"));
          }
        `,
        "core/shop/tests/joins.rs": `
          fn opens() {
            let recipes = concat!(env!("CARGO_MANIFEST_DIR"), "/../../recipes");
            read(recipes.join("rye.txt"));
            read(format!("{}/../../recipes/sour/{name}", root()));
          }
        `,
        // Tests of two crates are built from a file outside both.
        "core/shop/tests/shares.rs": '#[path = "../../shared.rs"] mod shared;',
        "core/oven/tests/shares.rs": '#[path = "../../shared.rs"] mod shared;',
        "core/shared.rs": `
          fn opens() {
            read("shop/src/menu.txt");
            build(["build", "--bin", "bakery-oven"]);
          }
        `,
        "core/prices.json": "{}",
        "recipes/rye.txt": "",
        "recipes/sweet/bun.txt": "",
        "recipes/sour/loaf.txt": "",
      });
      const options = {
        root,
        workspace: "core",
        crates: await cargoCrates(root, "core"),
        targets: await cargoTargets(root, "core"),
      };
      const reads = Object.fromEntries(sourceReads(options));
      const shared = {
        paths: ["core/shop/src/menu.txt"],
        packages: ["bakery-oven"],
      };
      const shares = { paths: ["core/shared.rs"], packages: [] };
      expect(reads).toEqual({
        "core/shared.rs": shared,
        "core/oven/tests/shares.rs": shares,
        "core/shop/tests/shares.rs": shares,
        "core/shop/src/lib.rs": { paths: ["core/prices.json"], packages: [] },
        "core/shop/tests/opens.rs": {
          paths: ["recipes/rye.txt", "recipes/sweet/", "recipes/sour/"],
          packages: ["bakery-oven"],
        },
        "core/shop/tests/joins.rs": {
          paths: ["recipes/sour/", "recipes/rye.txt"],
          packages: [],
        },
      });

      const deleted = new Set([
        "core/prices.json",
        "recipes/rye.txt",
        "recipes/sweet/bun.txt",
        "recipes/sour/loaf.txt",
      ]);
      for (const file of ["core/prices.json", "recipes"]) {
        await Deno.remove(path.join(root, file), { recursive: true });
      }
      expect(Object.fromEntries(sourceReads(options))).toEqual({
        "core/shared.rs": shared,
        "core/oven/tests/shares.rs": shares,
        "core/shop/tests/shares.rs": shares,
        "core/shop/tests/opens.rs": { paths: [], packages: ["bakery-oven"] },
      });
      expect(
        Object.fromEntries(sourceReads({ ...options, changed: deleted })),
      ).toEqual(reads);
    } finally {
      await removeDirectory(root);
    }
  });
});
