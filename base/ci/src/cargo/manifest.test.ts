import { removeDirectory } from "@commonfabric/test-support/remove-directory";
import { afterEach, describe, it } from "@commonfabric/test-support/test";
import { expect } from "@std/expect";
import * as path from "@std/path";
import { type DeclaredPackage, readWorkspace } from "./manifest.ts";

describe("manifest", () => {
  const made: string[] = [];

  /**
   * A workspace holding `files`, each a path relative to it and its text, or
   * the path a symbolic link in its place points to.
   */
  async function workspace(
    files: Record<string, string | { link: string }>,
  ): Promise<string> {
    const root = await Deno.realPath(await Deno.makeTempDir());
    made.push(root);
    for (const [file, entry] of Object.entries(files)) {
      const at = path.join(root, file);
      await Deno.mkdir(path.dirname(at), { recursive: true });
      if (typeof entry === "string") await Deno.writeTextFile(at, entry);
      else await Deno.symlink(entry.link, at);
    }
    return root;
  }

  /** Each package's targets, as kind, name and root relative to `root`. */
  const summary = (root: string, packages: readonly DeclaredPackage[]) =>
    Object.fromEntries(
      packages.map(({ name, targets }) => [
        name,
        targets.map((
          { kind, name, root: at, test, harness, requiredFeatures },
        ) =>
          [
            `${kind} ${name} ${path.relative(root, at)}`,
            ...test ? [] : ["untested"],
            ...harness ? [] : ["unharnessed"],
            ...requiredFeatures.map((feature) => `needs ${feature}`),
          ].join(" ")
        ).sort(),
      ]),
    );

  /** A workspace of one member, `a`, whose manifest ends with `text`. */
  const member = (
    text: string,
    files: Record<string, string | { link: string }> = {},
  ) => ({
    "Cargo.toml": '[workspace]\nmembers = ["a"]\n',
    "a/Cargo.toml": `[package]\nname = "a"\nedition = "2024"\n${text}\n`,
    "a/src/lib.rs": "",
    ...files,
  });

  afterEach(async () => {
    for (const dir of made.splice(0)) await removeDirectory(dir);
  });

  describe("readWorkspace()", () => {
    it("returns the targets Cargo finds and those the manifests declare", async () => {
      const root = await workspace({
        "Cargo.toml":
          '[workspace]\nmembers = ["kit", "./util"]\nresolver = "3"\n',
        "kit/Cargo.toml": [
          "[package]",
          'name = "kit-core"',
          'edition = "2024"',
          "",
          "[lib]",
          'crate-type = ["cdylib", "rlib"]',
          "",
          "[[bin]]",
          'name = "server"',
          'path = "src/main.rs"',
          "",
          "[[test]]",
          'name = "figures"',
          "harness = false",
          "",
          "[[test]]",
          'name = "nested"',
          "",
          "[[example]]",
          'name = "tour"',
          "test = true",
          'required-features = ["tooling"]',
          "",
          "[[bench]]",
          'name = "speed"',
          'path = "measure/speed.rs"',
          "",
          "[dependencies]",
          'util = { path = "../util" }',
          "",
          "[target.'cfg(unix)'.dev-dependencies]",
          'util = { path = "../util" }',
        ].join("\n"),
        "kit/src/lib.rs": "",
        "kit/src/main.rs": "",
        "kit/src/bin/tool.rs": "",
        "kit/src/bin/helper/main.rs": "",
        "kit/src/bin/helper/part.rs": "",
        "kit/tests/figures.rs": "",
        "kit/tests/nested/main.rs": "",
        "kit/tests/wire.rs": "",
        "kit/tests/README.md": "",
        "kit/tests/.hidden.rs": "",
        "kit/examples/tour.rs": "",
        "kit/examples/plain.rs": "",
        "kit/benches/other.rs": "",
        "kit/measure/speed.rs": "",
        "util/Cargo.toml": '[package]\nname = "util"\nedition = "2021"\n',
        "util/src/main.rs": "",
      });
      const packages = await readWorkspace(root);
      expect(summary(root, packages)).toEqual({
        "kit-core": [
          "bench other kit/benches/other.rs untested",
          "bench speed kit/measure/speed.rs untested",
          "bin helper kit/src/bin/helper/main.rs",
          "bin server kit/src/main.rs",
          "bin tool kit/src/bin/tool.rs",
          "example plain kit/examples/plain.rs untested",
          "example tour kit/examples/tour.rs needs tooling",
          "lib kit_core kit/src/lib.rs",
          "test figures kit/tests/figures.rs unharnessed",
          "test nested kit/tests/nested/main.rs",
          "test wire kit/tests/wire.rs",
        ],
        util: ["bin util util/src/main.rs"],
      });
      expect(packages.find(({ name }) => name === "util")?.directory).toBe(
        path.join(root, "util"),
      );
    });

    it("returns a package's features with its optional dependencies' implicit ones", async () => {
      const root = await workspace(member([
        "[features]",
        'default = ["fast"]',
        'fast = ["serde/std"]',
        'quiet = ["dep:log"]',
        "[dependencies]",
        'serde = { version = "1", optional = true }',
        'log = { version = "1", optional = true }',
        'plain = "1"',
        "[target.'cfg(unix)'.build-dependencies]",
        'cc = { version = "1", optional = true }',
      ].join("\n")));
      const [a] = await readWorkspace(root);
      expect(a?.features).toEqual({
        default: ["fast"],
        fast: ["serde/std"],
        quiet: ["dep:log"],
        serde: ["dep:serde"],
        cc: ["dep:cc"],
      });
    });

    it("returns each member a package depends on with what it can turn on there", async () => {
      const crate = (name: string) => ({
        [`${name}/Cargo.toml`]:
          `[package]\nname = "${name}"\nedition = "2024"\n`,
        [`${name}/src/lib.rs`]: "",
      });
      const root = await workspace({
        "Cargo.toml": '[workspace]\nmembers = ["a", "b", "c"]\n',
        "a/Cargo.toml": [
          "[package]",
          'name = "a"',
          'edition = "2024"',
          "[features]",
          'fast = ["b/y", "c?/z"]',
          "[dependencies]",
          'b = { path = "../b", features = ["x"] }',
          'serde = { version = "1", features = ["std"] }',
          "[dev-dependencies]",
          'c = { path = "../c", default-features = false, optional = false }',
        ].join("\n"),
        "a/src/lib.rs": "",
        ...crate("b"),
        ...crate("c"),
      });
      const packages = await readWorkspace(root);
      expect(Object.fromEntries(packages.map(({ name, dependsOn }) => [
        name,
        Object.fromEntries(
          Object.entries(dependsOn).map(([at, turned]) => [
            path.relative(root, at),
            turned,
          ]),
        ),
      ]))).toEqual({
        a: { b: ["default", "x", "y"], c: ["z"] },
        b: {},
        c: {},
      });
    });

    it("throws for what Cargo refuses and for what the reading does not follow", async () => {
      const unfollowed = "does not follow: extend the reading";
      const refused: [Record<string, string | { link: string }>, string][] = [
        [{ "Cargo.toml": "[workspace" }, "cannot be read as a Cargo manifest"],
        [
          { "Cargo.toml": '[workspace]\nmembers = ["gone"]\n' },
          "gone/Cargo.toml cannot be read",
        ],
        [{ "Cargo.toml": "[workspace]\nmembers = 3\n" }, "`members`"],
        [{ "Cargo.toml": "workspace = 3\n" }, "`workspace`"],
        [{ "Cargo.toml": '[package]\nname = "a"\n' }, "no `[workspace]`"],
        [
          { "Cargo.toml": '[workspace]\n[package]\nname = "a"\n' },
          "a root `[package]`",
        ],
        [
          { "Cargo.toml": '[workspace]\nexclude = ["b"]\n' },
          "`workspace.exclude`",
        ],
        [
          { "Cargo.toml": '[workspace]\nmembers = ["crates/*"]\n' },
          "the member `crates/*`",
        ],
        [
          { "Cargo.toml": '[workspace]\nmembers = ["../a"]\n' },
          "the member `../a`",
        ],
        [
          {
            ...member(""),
            "a/Cargo.toml": '[package]\nversion = "1"\nedition = "2024"\n',
          },
          "names no package",
        ],
        [
          { ...member(""), "a/Cargo.toml": '[package]\nname = "a"\n' },
          "the 2015 edition",
        ],
        [member("[project]"), "`[project]`"],
        [member("[dev_dependencies]"), "`dev_dependencies`"],
        [
          {
            ...member(""),
            "a/Cargo.toml":
              '[package]\nname = "a"\nedition = "2024"\nautotests = false\n',
          },
          "`package.autotests`",
        ],
        [
          {
            ...member(""),
            "a/Cargo.toml":
              'lib = 3\n[package]\nname = "a"\nedition = "2024"\n',
          },
          "`lib` in",
        ],
        [member('[lib]\nname = "b"'), "`lib.name`"],
        [
          { ...member("[lib]"), "a/src/lib.rs": { link: "gone.rs" } },
          "a `[lib]` with no `src/lib.rs`",
        ],
        [
          {
            ...member(""),
            "a/Cargo.toml":
              'test = 3\n[package]\nname = "a"\nedition = "2024"\n',
          },
          "`test` in",
        ],
        [member('[[test]]\npath = "t.rs"'), "a `test` of"],
        [member('[[test]]\nname = "t"\ndoctest = false'), "`test.doctest`"],
        [member('[[test]]\nname = "t"\npath = 3'), "`path` in"],
        [member('[[test]]\nname = "t"\npath = "../t.rs"'), "the test path"],
        [member('[[test]]\nname = "t"'), "Cargo finds 0 files for it"],
        [
          member('[[test]]\nname = "t"', {
            "a/tests/t.rs": "",
            "a/tests/t/main.rs": "",
          }),
          "Cargo finds 2 files for it",
        ],
        [
          member('[[test]]\nname = "t"\nharness = 1', { "a/tests/t.rs": "" }),
          "`harness` in",
        ],
        [
          member("[target.'cfg(unix)'.build_dependencies]"),
          "`target.cfg(unix).build_dependencies`",
        ],
        [
          member('[dev-dependencies]\nx = { version = "1", optional = true }'),
          "cannot be optional",
        ],
        [
          member("", { "a/tests/t.rs": { link: "../src/lib.rs" } }),
          "`tests/t.rs`",
        ],
        [member("[features]\nfast = [1]"), "`features.fast`"],
        [member("[target]\nnothing = 1"), "`target.nothing`"],
        [member("[dependencies]\nx = 1"), "neither a version nor a table"],
        [member("[dependencies]\nx = { path = 1 }"), "`path` in"],
        [
          member('[dependencies]\nx = { version = "1", optional = "yes" }'),
          "`optional` in",
        ],
        [
          member("[dependencies]\nx = { workspace = true }"),
          "the inherited dependency `x`",
        ],
        [
          member(
            '[dependencies]\nx = { version = "1", default_features = false }',
          ),
          "`default_features` of `x`",
        ],
        [
          member('[dependencies]\nx = { version = "1", features = "std" }'),
          "`dependencies.x.features` in",
        ],
        [
          member('[dependencies]\nb = { path = "../b" }', {
            "b/Cargo.toml": '[package]\nname = "b"\nedition = "2024"\n',
          }),
          "no member",
        ],
      ];
      for (const [files, message] of refused) {
        const root = await workspace(files);
        const error = await readWorkspace(root).then(() => undefined, (e) => e);
        expect([message, error instanceof Error && error.message]).toEqual([
          message,
          expect.stringContaining(message),
        ]);
      }
      const root = await workspace({
        "Cargo.toml": '[workspace]\nexclude = ["b"]\n',
      });
      await expect(readWorkspace(root)).rejects.toThrow(unfollowed);
    });
  });
});
