import { removeDirectory } from "@commonfabric/test-support/remove-directory";
import { describe, it } from "@commonfabric/test-support/test";
import { expect } from "@std/expect";
import * as path from "@std/path";
import { modulesOf } from "./modules.ts";

/**
 * The modules of the target rooted at `root` in a directory holding
 * `files`, each a path relative to it and its text, and the files that hold
 * a test, with every file named relative to that directory.
 */
async function treeIn(
  files: Record<string, string>,
  root: string,
): Promise<{ modules: Record<string, readonly string[]>; tested: string[] }> {
  const directory = await Deno.realPath(await Deno.makeTempDir());
  try {
    for (const [file, text] of Object.entries(files)) {
      await Deno.mkdir(path.dirname(path.join(directory, file)), {
        recursive: true,
      });
      await Deno.writeTextFile(path.join(directory, file), text);
    }
    const tree = await modulesOf(path.join(directory, root));
    const relative = (file: string) => path.relative(directory, file);
    return {
      modules: Object.fromEntries(
        [...tree.modules].map(([module, at]) => [module, at.map(relative)]),
      ),
      tested: [...tree.tested].map(relative).sort(),
    };
  } finally {
    await removeDirectory(directory);
  }
}

/** The modules alone, as `treeIn()` gives them. */
async function modulesIn(
  files: Record<string, string>,
  root: string,
): Promise<Record<string, readonly string[]>> {
  return (await treeIn(files, root)).modules;
}

describe("modulesOf()", () => {
  it("finds a crate root's modules beside it, and a file's in a directory named for it", async () => {
    expect(
      await modulesIn({
        "src/lib.rs": "mod plain;\npub mod nested;\n#[cfg(test)] mod tests;\n",
        "src/plain.rs": "",
        "src/nested/mod.rs": "pub(crate) mod inner;\n",
        "src/nested/inner.rs": "",
        "src/tests.rs": "mod deeper;\n",
        "src/tests/deeper.rs": "",
      }, "src/lib.rs"),
    ).toEqual({
      "": ["src/lib.rs"],
      plain: ["src/plain.rs"],
      nested: ["src/nested/mod.rs"],
      "nested::inner": ["src/nested/inner.rs"],
      tests: ["src/tests.rs"],
      "tests::deeper": ["src/tests/deeper.rs"],
    });
  });

  it("finds an integration test's shared modules beside it, as for any crate root", async () => {
    expect(
      await modulesIn({
        "tests/wire.rs": "mod support;\n",
        "tests/support/mod.rs": "",
      }, "tests/wire.rs"),
    ).toEqual({
      "": ["tests/wire.rs"],
      support: ["tests/support/mod.rs"],
    });
  });

  it("lists no module written inline, nor a file no module is written in", async () => {
    expect(
      await modulesIn({
        "src/lib.rs": "mod tests {\n    #[test]\n    fn adds() {}\n}\n",
        "src/unused.rs": "",
      }, "src/lib.rs"),
    ).toEqual({ "": ["src/lib.rs"] });
  });

  it("follows a path attribute from the declaring file's directory, and finds that file's modules beside it", async () => {
    expect(
      await modulesIn({
        "tests/wire.rs":
          '#[path = "../shared/fixture.rs"]\n#[allow(dead_code)]\nmod fixture;\n',
        "shared/fixture.rs": "mod helper;\n",
        "shared/helper.rs": "",
      }, "tests/wire.rs"),
    ).toEqual({
      "": ["tests/wire.rs"],
      fixture: ["shared/fixture.rs"],
      "fixture::helper": ["shared/helper.rs"],
    });
  });

  it("keeps a path attribute to the declaration it marks, past comments and other attributes", async () => {
    expect(
      await modulesIn({
        "src/lib.rs": '#[path = "elsewhere.rs"]\nfn first() {}\nmod second;\n' +
          '#[path = "impl_third.rs"]\n/// The third.\n#[cfg(all(\n    unix,\n))]\n' +
          "mod third;\n",
        "src/second.rs": "",
        "src/impl_third.rs": "",
      }, "src/lib.rs"),
    ).toEqual({
      "": ["src/lib.rs"],
      second: ["src/second.rs"],
      third: ["src/impl_third.rs"],
    });
  });

  it("finds a module declared inside an inline module in a directory named for it", async () => {
    expect(
      await modulesIn({
        "src/lib.rs": 'mod outer {\n    mod helper;\n    #[path = "p.rs"]\n' +
          "    mod marked;\n}\nmod a { mod b; }\n",
        "src/outer/helper.rs": "",
        "src/outer/p.rs": "",
        "src/a/b.rs": "",
        "src/helper.rs": "",
      }, "src/lib.rs"),
    ).toEqual({
      "": ["src/lib.rs"],
      "outer::helper": ["src/outer/helper.rs"],
      "outer::marked": ["src/outer/p.rs"],
      "a::b": ["src/a/b.rs"],
    });
  });

  it("finds the modules of an inline module a path attribute marks in the directory it names", async () => {
    expect(
      await modulesIn({
        "src/lib.rs": '#[path = "other"]\nmod inner {\n    mod x;\n}\n',
        "src/other/x.rs": "",
        "src/inner/x.rs": "",
      }, "src/lib.rs"),
    ).toEqual({ "": ["src/lib.rs"], "inner::x": ["src/other/x.rs"] });
  });

  it("counts the tests a macro's rules write", async () => {
    expect(
      await treeIn({
        "src/lib.rs":
          "macro_rules! check {\n    ($n:ident) => { #[test] fn $n() {} };\n}\n" +
          "check!(a);\nmod kept;\n",
        "src/kept.rs": "",
      }, "src/lib.rs"),
    ).toEqual({
      modules: { "": ["src/lib.rs"], kept: ["src/kept.rs"] },
      tested: ["src/lib.rs"],
    });
  });

  it("throws for a module or a file a macro's rules declare or include", async () => {
    const rules = (body: string) =>
      modulesIn(
        { "src/lib.rs": `macro_rules! m {\n    ${body}\n}\n` },
        "src/lib.rs",
      );
    await expect(rules("() => { mod gone; };")).rejects.toThrow(
      "src/lib.rs has a module a macro's rules declare",
    );
    await expect(rules("($n:ident) => { mod $n; };")).rejects.toThrow(
      "src/lib.rs has a module a macro's rules declare",
    );
    await expect(rules('() => { include!("x.rs"); };')).rejects.toThrow(
      "src/lib.rs has an include! in a macro's rules",
    );
  });

  it("reads past comments and literals that hold text like a declaration", async () => {
    expect(
      await modulesIn({
        "src/lib.rs": '//! include!("gone.rs")\n/* /* */ mod gone;\n */\n' +
          'const SOURCE: &str = "\\nmod gone;\\n";\n' +
          'const RAW: &str = r#"\nmod gone;\n"#;\n' +
          "fn f<'a>(x: &'a str) -> char { '{' }\nmod kept;\n",
        "src/kept.rs": "",
      }, "src/lib.rs"),
    ).toEqual({ "": ["src/lib.rs"], kept: ["src/kept.rs"] });
  });

  it("counts a file pasted in with include! among the files of the module pasting it", async () => {
    expect(
      await treeIn({
        "tests/scale.rs": 'include!("support/directory.rs");\n' +
          'mod inner {\n    include!("support/directory.rs");\n}\n' +
          'include!(concat!(env!("OUT_DIR"), "/built.rs"));\n',
        "tests/support/directory.rs": "#[test]\nfn lists() {}\n",
      }, "tests/scale.rs"),
    ).toEqual({
      modules: { "": ["tests/scale.rs", "tests/support/directory.rs"] },
      tested: ["tests/support/directory.rs"],
    });
  });

  it("finds a module a macro's body declares as though the file declared it", async () => {
    expect(
      await modulesIn({
        "src/lib.rs": "select! {\n    full {\n        mod rows;\n    }\n}\n",
        "src/rows.rs": "",
      }, "src/lib.rs"),
    ).toEqual({ "": ["src/lib.rs"], rows: ["src/rows.rs"] });
  });

  it("lists once a module declared twice, as under two configurations", async () => {
    expect(
      await modulesIn({
        "src/lib.rs": "#[cfg(unix)]\nmod rows;\n#[cfg(not(unix))]\nmod rows;\n",
        "src/rows.rs": "",
      }, "src/lib.rs"),
    ).toEqual({ "": ["src/lib.rs"], rows: ["src/rows.rs"] });
  });

  it("lists every file of a module each configuration writes in a different one", async () => {
    expect(
      await modulesIn({
        "src/lib.rs": '#[cfg(unix)]\n#[path = "unix.rs"]\nmod sys;\n' +
          '#[cfg(windows)]\n#[path = "windows.rs"]\nmod sys;\n',
        "src/unix.rs": "",
        "src/windows.rs": "",
      }, "src/lib.rs"),
    ).toEqual({ "": ["src/lib.rs"], sys: ["src/unix.rs", "src/windows.rs"] });
  });

  it("says which files hold a test", async () => {
    expect(
      (await treeIn({
        "src/lib.rs":
          "mod plain;\nmod sync;\nmod spawned;\n#[cfg(test)]\nmod config;\n" +
          "mod rooted;\n#[cfg_attr(all(test, unix), derive(Debug))]\nstruct Shown;\n" +
          "#[cfg_attr(a, cfg_attr(test, derive(Debug)))]\nstruct Nested;\n" +
          "#[cfg_attr(all(), allow(clippy::tests_outside_test_module))]\nfn f() {}\n",
        "src/plain.rs": "fn f() {}\n",
        "src/sync.rs": "#[test]\nfn adds() {}\n",
        "src/spawned.rs":
          '#[tokio::test(flavor = "multi_thread")]\nasync fn runs() {}\n',
        "src/config.rs": "#[cfg(test)]\nfn helper() {}\n",
        "src/rooted.rs": "#[::tokio::test]\nasync fn rooted() {}\n",
      }, "src/lib.rs")).tested,
    ).toEqual(["src/rooted.rs", "src/spawned.rs", "src/sync.rs"]);
  });

  it("throws for a module whose file is not where Rust would look for it", async () => {
    await expect(modulesIn({ "src/lib.rs": "mod gone;\n" }, "src/lib.rs"))
      .rejects.toThrow("gone.rs or gone/mod.rs");
    await expect(
      modulesIn(
        { "src/lib.rs": '#[path = "gone.rs"]\nmod gone;\n' },
        "src/lib.rs",
      ),
    ).rejects.toThrow(
      "declares the module gone in gone.rs, which is not there",
    );
    await expect(
      modulesIn({
        "src/lib.rs": "mod twice;\n",
        "src/twice.rs": "",
        "src/twice/mod.rs": "",
      }, "src/lib.rs"),
    ).rejects.toThrow("has both twice.rs and twice/mod.rs");
    await expect(
      modulesIn({
        "src/lib.rs": "mod again;\n",
        "src/again.rs": '#[path = "again.rs"]\nmod again;\n',
      }, "src/lib.rs"),
    ).rejects.toThrow("is a module inside itself");
  });

  it("throws for the forms it does not follow, naming the file and the form", async () => {
    const reading = (files: Record<string, string>) =>
      modulesIn({ "src/x.rs": "", ...files }, "src/lib.rs");
    const forms: [text: string, form: string][] = [
      ['#[path = "x\\x2ers"]\nmod x;\n', "a path written with an escape"],
      ['#[path = "/x.rs"]\nmod x;\n', "an absolute path"],
      ['include!("/x.rs");\n', "an absolute path"],
      [
        '#[cfg_attr(unix, path = "x.rs")]\nmod x;\n',
        "a path or a test attribute given through cfg_attr",
      ],
      [
        "#[cfg_attr(unix, test)]\nfn t() {}\n",
        "a path or a test attribute given through cfg_attr",
      ],
      [
        '#[path = "x.rs"]\n#[path = "x.rs"]\nmod x;\n',
        "two path attributes on one item",
      ],
      ["#[test_case(1)]\nfn t(n: u8) {}\n", "the test attribute test_case"],
      ["#[rstest]\nfn t() {}\n", "the test attribute rstest"],
      [
        'include!["x.rs"];\n',
        "an include! of other than one literal in parentheses",
      ],
      [
        'include!("x.rs",);\n',
        "an include! of other than one literal in parentheses",
      ],
      [
        'include!(concat!("OUT_DIR", "/x.rs"));\n',
        "an include! of other than one literal in parentheses",
      ],
      [
        'include!(concat!(env!("CARGO_MANIFEST_DIR"), "/x.rs"));\n',
        "an include! of other than one literal in parentheses",
      ],
    ];
    for (const [text, form] of forms) {
      await expect(reading({ "src/lib.rs": text })).rejects.toThrow(
        `src/lib.rs has ${form}, which the module reading`,
      );
    }
    await expect(reading({ "src/lib.rs": 'include!("gone.rs");\n' }))
      .rejects.toThrow("src/lib.rs pastes in");
    await expect(
      reading({ "src/lib.rs": 'include!("x.rs");\n', "src/x.rs": "mod y;\n" }),
    ).rejects.toThrow("declares a module or pastes in a file");
  });

  it("finds an outermost inline module a path attribute marks from the declaring file's directory, in a file whose modules are in a directory of its own", async () => {
    expect(
      await modulesIn({
        "src/lib.rs": "mod foo;\n",
        "src/foo.rs": '#[path = "other"]\nmod inner {\n    mod x;\n}\n',
        "src/other/x.rs": "",
      }, "src/lib.rs"),
    ).toEqual({
      "": ["src/lib.rs"],
      foo: ["src/foo.rs"],
      "foo::inner::x": ["src/other/x.rs"],
    });
  });

  it("throws for source whose literal, comment or bracket is not closed, naming the file", async () => {
    const reading = (text: string) =>
      modulesIn({ "src/lib.rs": text }, "src/lib.rs");
    for (
      const [text, unclosed] of [
        ['const X: &str = r#"x";\n', "a raw string literal"],
        ['const X: &str = "x;\n', "a string literal"],
        ["/* /* */ mod x;\n", "a block comment"],
        ["#[cfg(test\nmod x;\n", "a bracket"],
      ]
    ) {
      await expect(reading(text!)).rejects.toThrow(
        `src/lib.rs has ${unclosed} that is not closed`,
      );
    }
  });
});
