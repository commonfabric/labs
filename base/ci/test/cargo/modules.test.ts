import { removeDirectory } from "@commonfabric/test-support/remove-directory";
import { describe, it } from "@commonfabric/test-support/test";
import { expect } from "@std/expect";
import * as path from "@std/path";
import { modulesOf } from "../../src/cargo/modules.ts";

/**
 * A crate writing its modules in every form `modulesOf()` follows, each
 * file a path relative to the crate's directory and its text.
 */
const CRATE: Record<string, string> = {
  "src/lib.rs": [
    "mod plain;",
    "pub mod nested;",
    "mod file;",
    '#[path = "elsewhere/marked.rs"]',
    "mod marked;",
    "mod outer {",
    "    mod helper;",
    '    #[path = "p.rs"]',
    "    mod pathed;",
    "}",
    '#[path = "other"]',
    "mod renamed {",
    "    mod x;",
    "}",
    "mod pasting {",
    '    include!("pasted.rs");',
    "}",
    "#[cfg(test)]",
    "mod tests;",
    "macro_rules! check {",
    "    ($n:ident) => { #[test] fn $n() {} };",
    "}",
    "check!(adds);",
    "",
  ].join("\n"),
  "src/plain.rs": "",
  "src/nested/mod.rs": "mod inner;\n",
  "src/nested/inner.rs": "",
  // A file whose modules are in a directory named for it, where the forms
  // below resolve otherwise than beside a crate root.
  "src/file.rs": [
    "mod child;",
    '#[path = "../shared/up.rs"]',
    "mod up;",
    "mod i {",
    '    #[path = "p.rs"]',
    "    mod p;",
    "}",
    '#[path = "o"]',
    "mod j {",
    "    mod z;",
    "}",
    "mod k {",
    '    include!("pasted_by_file.rs");',
    "}",
    "",
  ].join("\n"),
  "src/file/child.rs": "",
  "shared/up.rs": "",
  "src/file/i/p.rs": "",
  "src/o/z.rs": "",
  "src/pasted_by_file.rs": "fn pasted_by_file() {}\n",
  "src/elsewhere/marked.rs": "mod beside;\n",
  "src/elsewhere/beside.rs": "",
  "src/outer/helper.rs": "",
  "src/outer/p.rs": "",
  "src/other/x.rs": "",
  "src/pasted.rs": "fn pasted() {}\n",
  "src/tests.rs": "#[test]\nfn passes() {}\n",
};

describe("modules", () => {
  it("lists every file rustc reads to build a crate's tests", async () => {
    // rustc's dependency information names each source file it read, so
    // the files `modulesOf()` gives are those exactly.

    const root = await Deno.realPath(await Deno.makeTempDir());
    try {
      for (const [file, text] of Object.entries(CRATE)) {
        await Deno.mkdir(path.dirname(path.join(root, file)), {
          recursive: true,
        });
        await Deno.writeTextFile(path.join(root, file), text);
      }
      const output = await new Deno.Command("rustc", {
        args: [
          "--edition",
          "2021",
          "--crate-type",
          "lib",
          "--test",
          "--emit",
          "dep-info=deps.d",
          "src/lib.rs",
        ],
        cwd: root,
      }).output();
      expect(new TextDecoder().decode(output.stderr)).toBe("");
      const [rule] = (await Deno.readTextFile(path.join(root, "deps.d")))
        .split("\n");
      const read = rule!.slice(rule!.indexOf(":") + 1).trim().split(/\s+/)
        .map((file) => path.relative(root, path.resolve(root, file)))
        .sort();
      const { modules } = await modulesOf(path.join(root, "src/lib.rs"));
      expect(
        [...new Set([...modules.values()].flat())]
          .map((file) => path.relative(root, file)).sort(),
      ).toEqual(read);
      expect(read).toHaveLength(Object.keys(CRATE).length);
    } finally {
      await removeDirectory(root);
    }
  });
});
