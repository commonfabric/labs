/** Tests the three line-count policies used by the diff jump list. */

import { expect } from "@std/expect";

import {
  commentOnlyFiles,
  type DiffCountFileContext,
  diffCounts,
} from "../lib/view/diffcounts.ts";
import { parseDiff } from "../lib/view/diff.ts";
import { gitBlobName } from "./view-helpers.ts";
import {
  buildDiffDocument,
  type DiffFileLanguages,
} from "../lib/view/diffdoc.ts";
import {
  languageForFile,
  prepareLanguages,
} from "../lib/view/languages/language.ts";
import { plainTextLanguage } from "../lib/view/languages/plain-text/language.ts";
import { rustLanguage } from "../lib/view/languages/rust/language.ts";
import { describe, it } from "@commonfabric/test-support/test";
import { typeScriptLanguage } from "../lib/view/languages/typescript/language.ts";

await prepareLanguages([typeScriptLanguage]);

function contextLines(path: string, lines: readonly string[]) {
  return languageForFile(path).highlightLines(lines.join("\n"), path);
}

/** Both sides of a file read in the language its path selects. */
function sideLanguages(path: string): DiffFileLanguages {
  return {
    oldLanguage: languageForFile(path),
    newLanguage: languageForFile(path),
  };
}

/** Computes every count policy over one highlighted diff. */
function countsFor(
  text: string,
  contexts?: readonly DiffCountFileContext[],
) {
  const model = parseDiff(text)!;
  const { doc } = buildDiffDocument(text, model, {
    resolve: () => null,
    read: () => null,
  });
  return {
    normal: diffCounts(text, doc.lines, "normal", contexts),
    whitespace: diffCounts(text, doc.lines, "whitespace", contexts),
    comments: diffCounts(text, doc.lines, "comments", contexts),
  };
}

interface Side {
  readonly path: string;
  readonly before: readonly string[];
  readonly after: readonly string[];
  readonly header?: readonly string[];
}

/**
 * Decides each file of a diff that replaces every line of `before` with
 * `after`, judged with both complete sides in view.
 */
async function commentOnly(...files: Side[]): Promise<boolean[]> {
  const languages = files.map((file) => languageForFile(file.path));
  await prepareLanguages(languages);
  const diff = files.flatMap(({ path, before, after, header }) => [
    `diff --git a/${path} b/${path}`,
    ...(header ?? []),
    `index ${gitBlobName([...before, ""].join("\n"))}..${
      gitBlobName([...after, ""].join("\n"))
    }`,
    `--- a/${path}`,
    `+++ b/${path}`,
    `@@ -1,${before.length} +1,${after.length} @@`,
    ...before.map((line) => `-${line}`),
    ...after.map((line) => `+${line}`),
  ]);
  return commentOnlyFiles(
    [...diff, ""].join("\n"),
    files.map(({ path, before, after }) => ({
      languages: sideLanguages(path),
      oldLines: () => contextLines(path, [...before, ""]),
      newLines: () => contextLines(path, [...after, ""]),
    })),
  );
}

describe("diffcounts", () => {
  it("discounts whitespace-only pairs within each file", () => {
    const diff = [
      "diff --git a/a.ts b/a.ts",
      "--- a/a.ts",
      "+++ b/a.ts",
      "@@ -1 +1 @@",
      "-const value = 1; // same",
      "+const   value = 1; // same",
      "",
    ].join("\n");

    const counts = countsFor(diff);

    expect(counts.normal.totals).toEqual({ adds: 1, dels: 1 });
    expect(counts.whitespace.totals).toEqual({ adds: 0, dels: 0 });
  });

  it("discounts comment-only lines and comment-only edits", () => {
    const diff = [
      "diff --git a/a.ts b/a.ts",
      "--- a/a.ts",
      "+++ b/a.ts",
      "@@ -1,2 +1,2 @@",
      "-run(); // before",
      "-// removed explanation",
      "+run(); // after",
      "+  // replacement explanation",
      "",
    ].join("\n");

    const counts = countsFor(diff);

    expect(counts.whitespace.totals).toEqual({ adds: 2, dels: 2 });
    expect(counts.comments.totals).toEqual({ adds: 0, dels: 0 });
  });

  it("ignores documentation comments without treating strings as comments", () => {
    const diff = [
      "diff --git a/a.ts b/a.ts",
      "--- a/a.ts",
      "+++ b/a.ts",
      "@@ -1,2 +1,2 @@",
      "-/** old documentation */",
      '-const url = "https://old.example";',
      "+/** new documentation */",
      '+const url = "https://new.example";',
      "",
    ].join("\n");

    const counts = countsFor(diff);

    expect(counts.comments.totals).toEqual({ adds: 1, dels: 1 });
  });

  it("discounts Python docstrings, and counts the strings that are not docstrings", async () => {
    await prepareLanguages([languageForFile("tool.py")]);
    const diff = [
      "diff --git a/tool.py b/tool.py",
      "--- a/tool.py",
      "+++ b/tool.py",
      "@@ -1,4 +1,7 @@",
      " def run(x):",
      '-    """Old."""',
      '-    y = """Old."""',
      '+    """New.',
      "+",
      "+    Details, with \\n.",
      '+    """',
      '+    y = """New."""',
      "     return y",
      "",
    ].join("\n");

    expect(countsFor(diff).comments.totals).toEqual({ adds: 1, dels: 1 });
  });

  it("discounts a Python module's docstring, and counts the code that a hunk partway through a file shows after a docstring's end", async () => {
    await prepareLanguages([languageForFile("tool.py")]);
    const diff = (start: number) =>
      [
        "diff --git a/tool.py b/tool.py",
        "--- a/tool.py",
        "+++ b/tool.py",
        `@@ -${start},5 +${start},5 @@`,
        ' """',
        "-old",
        "+new",
        " ",
        " def run(x):",
        '     """',
        "",
      ].join("\n");

    expect(countsFor(diff(1)).comments.totals).toEqual({ adds: 0, dels: 0 });
    expect(countsFor(diff(12)).comments.totals).toEqual({ adds: 1, dels: 1 });
  });

  it("counts Markdown headings even though they share a display style", () => {
    const diff = [
      "diff --git a/readme.md b/readme.md",
      "--- a/readme.md",
      "+++ b/readme.md",
      "@@ -1 +1 @@",
      "-# Old heading",
      "+# New heading",
      "",
    ].join("\n");

    const counts = countsFor(diff);

    expect(counts.comments.totals).toEqual({ adds: 1, dels: 1 });
  });

  it("recognizes comments in files that use plain-text highlighting", () => {
    const diff = [
      "diff --git a/Main.java b/Main.java",
      "--- a/Main.java",
      "+++ b/Main.java",
      "@@ -1 +1 @@",
      "-void main() {} // old comment",
      "+void main() {} // new comment",
      "diff --git a/page.vue b/page.vue",
      "--- a/page.vue",
      "+++ b/page.vue",
      "@@ -1 +1 @@",
      "-<!-- old note -->",
      "+<!-- new note -->",
      "",
    ].join("\n");

    const counts = countsFor(diff);

    expect(counts.comments.totals).toEqual({ adds: 0, dels: 0 });
  });

  it("discounts a SQL block comment that spans hunks, and counts SQL code, in a .sql file read as plain text", () => {
    const diff = [
      "diff --git a/query.sql b/query.sql",
      "--- a/query.sql",
      "+++ b/query.sql",
      "@@ -1 +1 @@",
      "-/* old",
      "+/* new",
      "@@ -9 +9 @@",
      "-old */",
      "+new */",
      "@@ -20 +20 @@",
      "-select 1;",
      "+select 2;",
      "",
    ].join("\n");
    const plain = {
      languages: {
        oldLanguage: plainTextLanguage,
        newLanguage: plainTextLanguage,
      },
    };

    expect(countsFor(diff, [plain]).comments.totals).toEqual({
      adds: 1,
      dels: 1,
    });
  });

  it("recognizes fallback comment syntax across supported file families", () => {
    const cases = [
      ["query.sql", "-- old", "-- new"],
      ["query-block.sql", "/* old */", "/* new */"],
      ["script.lua", "-- old", "-- new"],
      ["module-line.hs", "-- old", "-- new"],
      [
        "module-nested.hs",
        "{- outer {- inner -} old -}",
        "{- outer {- inner -} new -}",
      ],
      ["code.lisp", "; old", "; new"],
    ];
    const diff = cases.flatMap(([path, oldLine, newLine]) => [
      `diff --git a/${path} b/${path}`,
      `--- a/${path}`,
      `+++ b/${path}`,
      "@@ -1 +1 @@",
      `-${oldLine}`,
      `+${newLine}`,
    ]).concat("").join("\n");

    expect(countsFor(diff).comments.totals).toEqual({ adds: 0, dels: 0 });
  });

  it("reads a comment marker after an escaped quote as part of a string in files without highlighting", () => {
    const diff = [
      "diff --git a/Main.java b/Main.java",
      "--- a/Main.java",
      "+++ b/Main.java",
      "@@ -1,2 +1,2 @@",
      '-call("a \\" // b"); // old',
      '-call("c \\" // d");',
      '+call("a \\" // b"); // new',
      '+call("c \\" // e");',
      "",
    ].join("\n");

    expect(countsFor(diff).comments.totals).toEqual({ adds: 1, dels: 1 });
  });

  it("discounts CSS comments, and counts the declarations beside them and text after a double slash", async () => {
    await prepareLanguages([languageForFile("style.css")]);
    const diff = [
      "diff --git a/style.css b/style.css",
      "--- a/style.css",
      "+++ b/style.css",
      "@@ -1,3 +1,4 @@",
      "-/* old note */",
      "-.a { color: red; } /* same */",
      "+/* new note */",
      "+.a { color: blue; } /* same */",
      "+// not a comment",
      " .b { }",
      "",
    ].join("\n");

    const counts = countsFor(diff);

    expect(counts.normal.totals).toEqual({ adds: 3, dels: 2 });
    expect(counts.comments.totals).toEqual({ adds: 2, dels: 1 });
  });

  it("does not treat an unquoted URL as a comment", () => {
    const diff = [
      "diff --git a/style.scss b/style.scss",
      "--- a/style.scss",
      "+++ b/style.scss",
      "@@ -1 +1 @@",
      "-background: url(https://old.example/image.png);",
      "+background: url(https://new.example/image.png);",
      "",
    ].join("\n");

    const counts = countsFor(diff);

    expect(counts.comments.totals).toEqual({ adds: 1, dels: 1 });
  });

  it("recognizes HTML comments through HTML highlighting", async () => {
    await prepareLanguages([languageForFile("page.html")]);
    const diff = [
      "diff --git a/page.html b/page.html",
      "--- a/page.html",
      "+++ b/page.html",
      "@@ -1,4 +1,4 @@",
      " <!--",
      "-old note",
      "+new note",
      " -->",
      "-<p>old <!-- note --></p>",
      "+<p>new <!-- note --></p>",
      "",
    ].join("\n");

    const counts = countsFor(diff);

    expect(counts.comments.totals).toEqual({ adds: 1, dels: 1 });
  });

  it("uses highlighter decisions for languages it understands", () => {
    const diff = [
      "diff --git a/config.yaml b/config.yaml",
      "--- a/config.yaml",
      "+++ b/config.yaml",
      "@@ -1 +1 @@",
      "-value: foo#old",
      "+value: foo#new",
      "",
    ].join("\n");

    const counts = countsFor(diff);

    expect(counts.comments.totals).toEqual({ adds: 1, dels: 1 });
  });

  it("tracks multiline fallback comments on each side of a hunk", () => {
    const diff = [
      "diff --git a/main.rs b/main.rs",
      "--- a/main.rs",
      "+++ b/main.rs",
      "@@ -1,3 +1,3 @@",
      " /*",
      "- * old note",
      "+ * new note",
      "  */",
      "diff --git a/page.vue b/page.vue",
      "--- a/page.vue",
      "+++ b/page.vue",
      "@@ -1,3 +1,3 @@",
      " <!--",
      "-old note",
      "+new note",
      " -->",
      "",
    ].join("\n");

    const counts = countsFor(diff);

    expect(counts.comments.totals).toEqual({ adds: 0, dels: 0 });
  });

  it("uses complete files when a comment opener precedes the first hunk", () => {
    const diff = [
      "diff --git a/main.rs b/main.rs",
      "--- a/main.rs",
      "+++ b/main.rs",
      "@@ -3 +3 @@",
      "- * old note",
      "+ * new note",
      "",
    ].join("\n");
    const counts = countsFor(diff, [{
      languages: sideLanguages("main.rs"),
      oldLines: () =>
        contextLines("main.rs", [
          "/*",
          " * hidden note",
          " * old note",
          " */",
        ]),
      newLines: () =>
        contextLines("main.rs", [
          "/*",
          " * hidden note",
          " * new note",
          " */",
        ]),
    }]);

    expect(counts.comments.totals).toEqual({ adds: 0, dels: 0 });
  });

  it("uses omitted file lines to resolve a multiline close", () => {
    const diff = [
      "diff --git a/main.rs b/main.rs",
      "--- a/main.rs",
      "+++ b/main.rs",
      "@@ -1,2 +1,2 @@",
      " /*",
      "- * old note",
      "+ * new note",
      "@@ -4 +4 @@",
      "-run_old();",
      "+run_new();",
      "",
    ].join("\n");
    const counts = countsFor(diff, [{
      languages: sideLanguages("main.rs"),
      oldLines: () =>
        contextLines("main.rs", [
          "/*",
          " * old note",
          " */",
          "run_old();",
        ]),
      newLines: () =>
        contextLines("main.rs", [
          "/*",
          " * new note",
          " */",
          "run_new();",
        ]),
    }]);

    expect(counts.comments.totals).toEqual({ adds: 1, dels: 1 });
  });

  it("uses omitted lines before interpreting later comment syntax", () => {
    const diff = [
      "diff --git a/main.rs b/main.rs",
      "--- a/main.rs",
      "+++ b/main.rs",
      "@@ -1,2 +1,2 @@",
      " /*",
      "- * old note",
      "+ * new note",
      "@@ -4,2 +4,2 @@",
      "-run_old();",
      "+run_new();",
      ' // say "hello */',
      "",
    ].join("\n");
    const counts = countsFor(diff, [{
      languages: sideLanguages("main.rs"),
      oldLines: () =>
        contextLines("main.rs", [
          "/*",
          " * old note",
          " */",
          "run_old();",
          '// say "hello */',
        ]),
      newLines: () =>
        contextLines("main.rs", [
          "/*",
          " * new note",
          " */",
          "run_new();",
          '// say "hello */',
        ]),
    }]);

    expect(counts.comments.totals).toEqual({ adds: 1, dels: 1 });
  });

  it("does not treat comments inside omitted Markdown code as syntax", () => {
    const diff = [
      "diff --git a/readme.md b/readme.md",
      "--- a/readme.md",
      "+++ b/readme.md",
      "@@ -4 +4 @@",
      "-old prose",
      "+new prose",
      "",
    ].join("\n");
    const counts = countsFor(diff, [{
      languages: sideLanguages("readme.md"),
      oldLines: () =>
        contextLines("readme.md", [
          "```html",
          "<!-- literal example",
          "```",
          "old prose",
        ]),
      newLines: () =>
        contextLines("readme.md", [
          "```html",
          "<!-- literal example",
          "```",
          "new prose",
        ]),
    }]);

    expect(counts.comments.totals).toEqual({ adds: 1, dels: 1 });
  });

  it("does not treat comments inside omitted indented Markdown as syntax", () => {
    const diff = [
      "diff --git a/readme.md b/readme.md",
      "--- a/readme.md",
      "+++ b/readme.md",
      "@@ -2 +2 @@",
      "-old prose",
      "+new prose",
      "",
    ].join("\n");
    const counts = countsFor(diff, [{
      languages: sideLanguages("readme.md"),
      oldLines: () =>
        contextLines("readme.md", [
          "    <!-- literal example",
          "old prose",
        ]),
      newLines: () =>
        contextLines("readme.md", [
          "    <!-- literal example",
          "new prose",
        ]),
    }]);

    expect(counts.comments.totals).toEqual({ adds: 1, dels: 1 });
  });

  it("tracks multiline fallback comments across diff hunks", () => {
    const diff = [
      "diff --git a/main.rs b/main.rs",
      "--- a/main.rs",
      "+++ b/main.rs",
      "@@ -1,3 +1,3 @@",
      " /*",
      "- * old nearby note",
      "+ * new nearby note",
      "  * unchanged note",
      "@@ -20,2 +20,2 @@",
      "- * old distant note",
      "+ * new distant note",
      "  */",
      "",
    ].join("\n");

    const counts = countsFor(diff);

    expect(counts.comments.totals).toEqual({ adds: 0, dels: 0 });
  });

  it("does not carry fallback comments past an omitted close", () => {
    const diff = [
      "diff --git a/main.rs b/main.rs",
      "--- a/main.rs",
      "+++ b/main.rs",
      "@@ -1,2 +1,2 @@",
      " /*",
      "- * old note",
      "+ * new note",
      "@@ -20 +20 @@",
      "-run_old();",
      "+run_new();",
      "",
    ].join("\n");

    const counts = countsFor(diff);

    expect(counts.comments.totals).toEqual({ adds: 1, dels: 1 });
  });

  it("carries fallback comments through contiguous hunks", () => {
    const diff = [
      "diff --git a/main.rs b/main.rs",
      "--- a/main.rs",
      "+++ b/main.rs",
      "@@ -1,2 +1,2 @@",
      " /*",
      "- * old first note",
      "+ * new first note",
      "@@ -3,2 +3,2 @@",
      "- * old second note",
      "+ * new second note",
      "  */",
      "",
    ].join("\n");

    const counts = countsFor(diff);

    expect(counts.comments.totals).toEqual({ adds: 0, dels: 0 });
  });

  it("carries fallback comments through several diff gaps", () => {
    const diff = [
      "diff --git a/main.rs b/main.rs",
      "--- a/main.rs",
      "+++ b/main.rs",
      "@@ -1,2 +1,2 @@",
      " /*",
      "- * old first note",
      "+ * new first note",
      "@@ -20 +20 @@",
      "- * old second note",
      "+ * new second note",
      "@@ -40,2 +40,2 @@",
      "- * old third note",
      "+ * new third note",
      "  */",
      "",
    ].join("\n");

    const counts = countsFor(diff);

    expect(counts.comments.totals).toEqual({ adds: 0, dels: 0 });
  });

  it("ignores quoted block closers after an omitted close", () => {
    const diff = [
      "diff --git a/main.rs b/main.rs",
      "--- a/main.rs",
      "+++ b/main.rs",
      "@@ -1,2 +1,2 @@",
      " /*",
      "- * old note",
      "+ * new note",
      "@@ -20,2 +20,2 @@",
      "-run_old();",
      "+run_new();",
      ' let marker = "*/";',
      "",
    ].join("\n");

    const counts = countsFor(diff);

    expect(counts.comments.totals).toEqual({ adds: 1, dels: 1 });
  });

  it("recognizes a block close after an unmatched quote", () => {
    const diff = [
      "diff --git a/main.rs b/main.rs",
      "--- a/main.rs",
      "+++ b/main.rs",
      "@@ -1,2 +1,2 @@",
      " /*",
      "- * old first note",
      "+ * new first note",
      "@@ -20,2 +20,2 @@",
      "- * old second note",
      "+ * new second note",
      ' * say "hello */',
      "",
    ].join("\n");

    const counts = countsFor(diff);

    expect(counts.comments.totals).toEqual({ adds: 0, dels: 0 });
  });

  it("ignores a block closer in a later line comment", () => {
    const diff = [
      "diff --git a/main.rs b/main.rs",
      "--- a/main.rs",
      "+++ b/main.rs",
      "@@ -1,2 +1,2 @@",
      " /*",
      "- * old note",
      "+ * new note",
      "@@ -20,2 +20,2 @@",
      "-run_old();",
      "+run_new();",
      ' // say "hello */',
      "",
    ].join("\n");

    const counts = countsFor(diff);

    expect(counts.comments.totals).toEqual({ adds: 1, dels: 1 });
  });

  it("preserves comment markers inside Rust raw strings", () => {
    const diff = [
      "diff --git a/main.rs b/main.rs",
      "--- a/main.rs",
      "+++ b/main.rs",
      "@@ -1 +1 @@",
      '-const TEXT: &str = r#"a " // old"#;',
      '+const TEXT: &str = r#"a " // new"#;',
      "",
    ].join("\n");

    const counts = countsFor(diff);

    expect(counts.comments.totals).toEqual({ adds: 1, dels: 1 });
  });

  it("preserves hash operators in shell parameter expansions", () => {
    const diff = [
      "diff --git a/run.sh b/run.sh",
      "--- a/run.sh",
      "+++ b/run.sh",
      "@@ -1 +1 @@",
      "-echo ${value#old}",
      "+echo ${value#new}",
      "",
    ].join("\n");

    const counts = countsFor(diff);

    expect(counts.comments.totals).toEqual({ adds: 1, dels: 1 });
  });

  it("uses each side's comment syntax when a rename changes extensions", () => {
    const diff = [
      "diff --git a/main.rs b/main.ts",
      "--- a/main.rs",
      "+++ b/main.ts",
      "@@ -1 +1 @@",
      "-run(); // old Rust note",
      "+run(); // new TypeScript note",
      "",
    ].join("\n");

    const counts = countsFor(diff);

    expect(counts.comments.totals).toEqual({ adds: 0, dels: 0 });
  });

  it("preserves HTML comment syntax inside Markdown code fences", () => {
    const diff = [
      "diff --git a/readme.md b/readme.md",
      "--- a/readme.md",
      "+++ b/readme.md",
      "@@ -1,3 +1,3 @@",
      " ```text",
      "-<!-- old literal -->",
      "+<!-- new literal -->",
      " ```",
      "",
    ].join("\n");

    const counts = countsFor(diff);

    expect(counts.comments.totals).toEqual({ adds: 1, dels: 1 });
  });

  it("ignores HTML comments after Markdown inline code", () => {
    const diff = [
      "diff --git a/readme.md b/readme.md",
      "--- a/readme.md",
      "+++ b/readme.md",
      "@@ -1 +1 @@",
      "-`same code` <!-- old note -->",
      "+`same code` <!-- new note -->",
      "",
    ].join("\n");

    const counts = countsFor(diff);

    expect(counts.comments.totals).toEqual({ adds: 0, dels: 0 });
  });

  it("preserves HTML comment syntax inside indented Markdown code", () => {
    const diff = [
      "diff --git a/readme.md b/readme.md",
      "--- a/readme.md",
      "+++ b/readme.md",
      "@@ -1 +1 @@",
      "-    <!-- old literal -->",
      "+    <!-- new literal -->",
      "",
    ].join("\n");

    const counts = countsFor(diff);

    expect(counts.comments.totals).toEqual({ adds: 1, dels: 1 });
  });

  it("preserves hash-prefixed data inside shell heredocs", () => {
    const diff = [
      "diff --git a/run.sh b/run.sh",
      "--- a/run.sh",
      "+++ b/run.sh",
      "@@ -1,3 +1,3 @@",
      " cat <<EOF",
      "-# old data",
      "+# new data",
      " EOF",
      "",
    ].join("\n");

    const counts = countsFor(diff);

    expect(counts.comments.totals).toEqual({ adds: 1, dels: 1 });
  });

  it("tracks multiple shell heredocs in declaration order", () => {
    const diff = [
      "diff --git a/run.sh b/run.sh",
      "--- a/run.sh",
      "+++ b/run.sh",
      "@@ -1,5 +1,5 @@",
      " cat <<A <<B",
      " first body",
      " A",
      "-# old second body",
      "+# new second body",
      " B",
      "",
    ].join("\n");

    const counts = countsFor(diff);

    expect(counts.comments.totals).toEqual({ adds: 1, dels: 1 });
  });

  it("carries shell heredocs through several diff gaps", () => {
    const diff = [
      "diff --git a/run.sh b/run.sh",
      "--- a/run.sh",
      "+++ b/run.sh",
      "@@ -1,2 +1,2 @@",
      " cat <<EOF",
      "-# old first body",
      "+# new first body",
      "@@ -20 +20 @@",
      "-# old second body",
      "+# new second body",
      "@@ -40,2 +40,2 @@",
      "-# old third body",
      "+# new third body",
      " EOF",
      "",
    ].join("\n");

    const counts = countsFor(diff);

    expect(counts.comments.totals).toEqual({ adds: 3, dels: 3 });
  });

  it("does not carry shell heredocs past an omitted terminator", () => {
    const diff = [
      "diff --git a/run.sh b/run.sh",
      "--- a/run.sh",
      "+++ b/run.sh",
      "@@ -1,2 +1,2 @@",
      " cat <<EOF",
      "-old data",
      "+new data",
      "@@ -20 +20 @@",
      "-# old comment",
      "+# new comment",
      "",
    ].join("\n");

    const counts = countsFor(diff);

    expect(counts.comments.totals).toEqual({ adds: 1, dels: 1 });
  });

  it("carries Rust raw strings through several diff gaps", () => {
    const diff = [
      "diff --git a/main.rs b/main.rs",
      "--- a/main.rs",
      "+++ b/main.rs",
      "@@ -1,2 +1,2 @@",
      ' let text = r#"',
      "-// old first data",
      "+// new first data",
      "@@ -20 +20 @@",
      "-// old second data",
      "+// new second data",
      "@@ -40,2 +40,2 @@",
      "-// old third data",
      "+// new third data",
      ' "#;',
      "",
    ].join("\n");

    const counts = countsFor(diff);

    expect(counts.comments.totals).toEqual({ adds: 3, dels: 3 });
  });

  it("recognizes a raw-string close after a backslash", () => {
    const diff = [
      "diff --git a/main.rs b/main.rs",
      "--- a/main.rs",
      "+++ b/main.rs",
      "@@ -1,2 +1,2 @@",
      ' let text = r#"',
      "-// old first data",
      "+// new first data",
      "@@ -20,2 +20,2 @@",
      "-// old second data",
      "+// new second data",
      ' \\"#;',
      "",
    ].join("\n");

    const counts = countsFor(diff);

    expect(counts.comments.totals).toEqual({ adds: 2, dels: 2 });
  });

  it("ignores raw-string closer text in a later ordinary string", () => {
    const diff = [
      "diff --git a/main.rs b/main.rs",
      "--- a/main.rs",
      "+++ b/main.rs",
      "@@ -1,2 +1,2 @@",
      ' let text = r#"',
      "-old raw data",
      "+new raw data",
      "@@ -20,2 +20,2 @@",
      "-// old comment",
      "+// new comment",
      ' let marker = "not a raw close: \\"#";',
      "",
    ].join("\n");

    const counts = countsFor(diff);

    expect(counts.comments.totals).toEqual({ adds: 1, dels: 1 });
  });

  it("does not start shell heredocs from arithmetic shifts", () => {
    const diff = [
      "diff --git a/run.sh b/run.sh",
      "--- a/run.sh",
      "+++ b/run.sh",
      "@@ -1,2 +1,2 @@",
      " x=$((1 << count))",
      "-# old comment",
      "+# new comment",
      "",
    ].join("\n");

    const counts = countsFor(diff);

    expect(counts.comments.totals).toEqual({ adds: 0, dels: 0 });
  });

  it("does not start shell heredocs from here-strings", () => {
    const diff = [
      "diff --git a/run.sh b/run.sh",
      "--- a/run.sh",
      "+++ b/run.sh",
      "@@ -1,2 +1,2 @@",
      " tr a b <<< word",
      "-# old comment",
      "+# new comment",
      "",
    ].join("\n");

    const counts = countsFor(diff);

    expect(counts.comments.totals).toEqual({ adds: 0, dels: 0 });
  });

  it("starts shell heredocs from escaped delimiters", () => {
    const diff = [
      "diff --git a/run.sh b/run.sh",
      "--- a/run.sh",
      "+++ b/run.sh",
      "@@ -1,3 +1,3 @@",
      " cat <<\\EOF",
      "-# old data",
      "+# new data",
      " EOF",
      "",
    ].join("\n");

    const counts = countsFor(diff);

    expect(counts.comments.totals).toEqual({ adds: 1, dels: 1 });
  });

  it("does not start shell heredocs from quoted operators", () => {
    const diff = [
      "diff --git a/run.sh b/run.sh",
      "--- a/run.sh",
      "+++ b/run.sh",
      "@@ -1,2 +1,2 @@",
      ' echo "example: <<EOF"',
      "-# old comment",
      "+# new comment",
      "",
    ].join("\n");

    const counts = countsFor(diff);

    expect(counts.comments.totals).toEqual({ adds: 0, dels: 0 });
  });

  it("does not read a Rust lifetime's quote as opening a literal", () => {
    const diff = [
      "diff --git a/main.rs b/main.rs",
      "--- a/main.rs",
      "+++ b/main.rs",
      "@@ -1 +1 @@",
      "-fn f(x: &'a str) {} // don't a",
      "+fn f(x: &'a str) {} // don't b",
      "",
    ].join("\n");

    expect(countsFor(diff).comments.totals).toEqual({ adds: 0, dels: 0 });
  });

  it("does not read a quote in a Rust character literal as opening a string", () => {
    const diff = [
      "diff --git a/main.rs b/main.rs",
      "--- a/main.rs",
      "+++ b/main.rs",
      "@@ -1 +1 @@",
      "-let q = ['\"', '\\''];  // a",
      "+let q = ['\"', '\\''];  // b",
      "",
    ].join("\n");

    expect(countsFor(diff).comments.totals).toEqual({ adds: 0, dels: 0 });
  });

  it("carries a Rust string that spans lines, with escaped quotes, within a hunk", () => {
    const diff = [
      "diff --git a/main.rs b/main.rs",
      "--- a/main.rs",
      "+++ b/main.rs",
      "@@ -1,3 +1,3 @@",
      ' let s = "one \\" still open',
      "-// two",
      "+// three",
      ' ";',
      "",
    ].join("\n");

    expect(countsFor(diff).comments.totals).toEqual({ adds: 1, dels: 1 });
  });

  it("does not read a Rust quote that may close a string as opening one when the hunk starts mid-file", () => {
    const diff = [
      "diff --git a/main.rs b/main.rs",
      "--- a/main.rs",
      "+++ b/main.rs",
      "@@ -10,3 +10,3 @@",
      ' end of help text";',
      "-let x = 1; // a",
      "+let x = 1; // b",
      "",
    ].join("\n");

    expect(countsFor(diff).comments.totals).toEqual({ adds: 0, dels: 0 });
  });

  it("does not carry a Rust string across a gap whose lines are not available", () => {
    const diff = [
      "diff --git a/main.rs b/main.rs",
      "--- a/main.rs",
      "+++ b/main.rs",
      "@@ -1,2 +1,2 @@",
      ' let s = "open',
      "-// one",
      "+// two",
      "@@ -20,2 +20,2 @@",
      ' let t = "x";',
      "-// a",
      "+// b",
      "",
    ].join("\n");

    expect(countsFor(diff).comments.totals).toEqual({ adds: 1, dels: 1 });
  });

  it("carries a Rust string opened before the hunk through the complete file's lines", () => {
    const diff = [
      "diff --git a/main.rs b/main.rs",
      "--- a/main.rs",
      "+++ b/main.rs",
      "@@ -3 +3 @@",
      "-// a",
      "+// b",
      "",
    ].join("\n");
    const side = (line: string) =>
      contextLines("main.rs", ['let s = "', "text", line, '";']);
    const counts = countsFor(diff, [{
      languages: sideLanguages("main.rs"),
      oldLines: () => side("// a"),
      newLines: () => side("// b"),
    }]);

    expect(counts.comments.totals).toEqual({ adds: 1, dels: 1 });
  });

  it("does not read raw strings in files that are not Rust", () => {
    const diff = [
      "diff --git a/notes.md b/notes.md",
      "--- a/notes.md",
      "+++ b/notes.md",
      "@@ -1 +1 @@",
      '-See r"x <!-- a -->',
      '+See r"x <!-- b -->',
      "",
    ].join("\n");

    expect(countsFor(diff).comments.totals).toEqual({ adds: 0, dels: 0 });
  });

  it("reads Rust's comment forms for a file chosen as Rust under another name", () => {
    const languages = {
      oldLanguage: rustLanguage,
      newLanguage: rustLanguage,
    };
    const diff = [
      "diff --git a/build.in b/build.in",
      "--- a/build.in",
      "+++ b/build.in",
      "@@ -1 +1 @@",
      "-fn main() {} // old",
      "+fn main() {} // new",
      "",
    ].join("\n");

    expect(countsFor(diff, [{ languages }]).comments.totals).toEqual({
      adds: 0,
      dels: 0,
    });
  });

  it("tracks nested block comments in Rust", () => {
    const diff = [
      "diff --git a/main.rs b/main.rs",
      "--- a/main.rs",
      "+++ b/main.rs",
      "@@ -1,2 +1,2 @@",
      " /* outer /* inner */",
      "-old outer */",
      "+new outer */",
      "",
    ].join("\n");

    const counts = countsFor(diff);

    expect(counts.comments.totals).toEqual({ adds: 0, dels: 0 });
  });

  it("discounts moved code across files when comments are ignored", () => {
    const diff = [
      "diff --git a/a.ts b/a.ts",
      "--- a/a.ts",
      "+++ b/a.ts",
      "@@ -1 +0,0 @@",
      "-moved();",
      "diff --git a/b.ts b/b.ts",
      "--- a/b.ts",
      "+++ b/b.ts",
      "@@ -0,0 +1 @@",
      "+ moved ( ) ; // relocated",
      "",
    ].join("\n");

    const counts = countsFor(diff);

    expect(counts.whitespace.totals).toEqual({ adds: 1, dels: 1 });
    expect(counts.comments.totals).toEqual({ adds: 0, dels: 0 });
    expect(counts.comments.files).toEqual([
      { adds: 0, dels: 0 },
      { adds: 0, dels: 0 },
    ]);
  });

  describe("commentOnlyFiles", () => {
    it("returns no files for text that is not a unified diff", () => {
      expect(commentOnlyFiles("just some text\n", [])).toEqual([]);
    });

    it("returns true for files whose changes touch only comments", async () => {
      expect(
        await commentOnly(
          {
            path: "comments.ts",
            before: ["// old explanation", "run();", "check(); // before"],
            after: [
              "// new explanation",
              "  /* added */  ",
              "run();",
              "check(); // after",
            ],
          },
          {
            path: "trailing.ts",
            before: ["go(); // x"],
            after: ["go(); // longer"],
          },
          {
            path: "inline.ts",
            before: ["call(/* a */ b);"],
            after: ["call(/* longer */ b);"],
          },
          {
            path: "script.sh",
            before: ["# old note", "run  # why"],
            after: ["# new note", "run  # because"],
          },
          {
            path: "config.toml",
            before: ["# a", "key = 1"],
            after: ["# b", "# c", "key = 1"],
          },
          {
            path: "tool.py",
            before: ["# a", "x = 1"],
            after: ["# b", "x = 1"],
          },
          {
            path: "layout.xml",
            before: ["<!-- a -->", "<a>x<!-- b -->y</a>"],
            after: ["<!-- c -->", "<a>x<!-- d -->y</a>"],
          },
          {
            path: "lib.rs",
            before: ["// a", "fn run() {} // b", "/* c /* d */ e */"],
            after: ["// f", "fn run() {} // g", "/* h /* d */ i */"],
          },
          {
            path: ".gitignore",
            before: ["# Build output", "dist/"],
            after: ["# Build output", "# from the bundler", "dist/"],
          },
          {
            path: "main.go",
            before: ["// a", "package main"],
            after: ["// b", "// c", "package main"],
          },
        ),
      ).toEqual([true, true, true, true, true, true, true, true, true, true]);
    });

    it("returns false for Rust doc comments, which are attributes, and true for a TypeScript doc comment", async () => {
      expect(
        await commentOnly(
          {
            path: "edited.rs",
            before: ["/// Old.", "fn run() {}"],
            after: ["/// New.", "fn run() {}"],
          },
          {
            path: "added.rs",
            before: ["fn run() {}"],
            after: ["//! Crate.", "fn run() {}"],
          },
          {
            path: "documented.ts",
            before: ["/** Old. */", "run();"],
            after: ["/** New. */", "run();"],
          },
        ),
      ).toEqual([false, false, true]);
    });

    it("returns true for a Python docstring that is edited, added, or removed", async () => {
      const header = ["def run(x):"];
      const body = ["    return x"];
      expect(
        await commentOnly(
          {
            path: "edited.py",
            before: ['"""Old."""', ...header, "    'Old.'", ...body],
            after: ['"""New."""', ...header, '    """New."""', ...body],
          },
          {
            path: "added.py",
            before: [...header, ...body],
            after: [...header, '    """Runs.', "", '    Twice."""', ...body],
          },
          {
            path: "removed.py",
            before: [...header, '    """Runs.', "", '    Twice."""', ...body],
            after: [...header, ...body],
          },
          {
            path: "crlf.py",
            before: ['"""Old."""\r', "x = 1\r"],
            after: ['"""Old.\r', "\r", '\\x41"""\r', "x = 1\r"],
          },
          {
            path: "inline.py",
            before: ['def run(): "Old."'],
            after: ['def run(): "New."'],
          },
          {
            path: "rules.bzl",
            before: [...header, '    """Old."""', ...body],
            after: [...header, '    """New."""', ...body],
          },
        ),
      ).toEqual([true, true, true, true, true, true]);
    });

    it("returns false when a Python string that is not a docstring changes, or code beside a docstring does", async () => {
      expect(
        await commentOnly(
          {
            path: "value.py",
            before: ['x = """Old."""'],
            after: ['x = """New."""'],
          },
          {
            path: "lines.py",
            before: ['x = """a', 'b"""'],
            after: ['x = """a', "", 'b"""'],
          },
          {
            path: "bytes.py",
            before: ["def run():", '    b"Old."'],
            after: ["def run():", '    b"New."'],
          },
          {
            path: "assigned.py",
            before: ['"""Doc."""'],
            after: ['x = """Doc."""'],
          },
          {
            path: "beside.py",
            before: ['def run(): """Old."""; go(1)'],
            after: ['def run(): """New."""; go(2)'],
          },
          {
            path: "swallowed.py",
            before: ['"""Doc."""', "go()"],
            after: ['"""Doc.', 'go()"""'],
          },
        ),
      ).toEqual(Array(6).fill(false));
    });

    it("returns true when a Python docstring that is the whole of a body is edited, and false when it is removed or replaced", async () => {
      const exception = ["class Gone(Exception):", '    """Gone."""'];
      const nested = [
        "class Store:",
        "    def get(self):  # note",
        '        """Get.',
        "",
        '        Again."""',
        "",
        "    def put(self):",
        '        """Put."""',
        "        go()",
      ];
      const without = (lines: readonly string[], ...dropped: number[]) =>
        lines.filter((_, index) => !dropped.includes(index));
      expect(
        await commentOnly(
          {
            path: "edited.py",
            before: exception,
            after: [exception[0], '    """Gone', "", '    now."""'],
          },
          {
            path: "nested.py",
            before: nested,
            after: nested.with(2, "        '''Get one.").with(
              4,
              "        Twice.'''",
            ),
          },
          { path: "other.py", before: nested, after: without(nested, 7) },
          { path: "gone.py", before: exception, after: without(exception, 1) },
          { path: "inner.py", before: nested, after: without(nested, 2, 3, 4) },
          {
            path: "replaced.py",
            before: [...exception, "x = 1"],
            after: [exception[0], "    # Gone.", "x = 1"],
          },
          {
            path: "rules.bzl",
            before: ["def rule():  # note", '    """Makes."""'],
            after: ["def rule():  # note"],
          },
        ),
      ).toEqual([true, true, true, false, false, false, false]);
    });

    it("returns true for an empty line added inside a block comment, and false for one added between comments", async () => {
      expect(
        await commentOnly(
          {
            path: "inside.kt",
            before: ["/* a", "b */", "val x = 1"],
            after: ["/* a", "", "b */", "val x = 1"],
          },
          {
            path: "inside.ts",
            before: ["/** a", "b */", "run();"],
            after: ["/** a", "", "", "b */", "run();"],
          },
          {
            path: "inside.jsonc",
            before: ["/* a", "b */", "{}"],
            after: ["/* a", "", "b */", "{}"],
          },
          {
            path: "inside.html",
            before: ["<script>", "/* a", "c", "b */", "run();", "</script>"],
            after: ["<script>", "/* a", "", "b */", "run();", "</script>"],
          },
          {
            path: "between.ts",
            before: ["// a", "// b", "run();"],
            after: ["// a", "", "// b", "run();"],
          },
          {
            path: "between.jsonc",
            before: ["/* a */", "/* b */", "{}"],
            after: ["/* a */", "", "/* b */", "{}"],
          },
          {
            path: "between.kt",
            before: ["// a", "// b", "val x = 1"],
            after: ["// a", "", "// b", "val x = 1"],
          },
          {
            path: "documentation.rs",
            before: ["/** a", "b */", "fn run() {}"],
            after: ["/** a", "", "b */", "fn run() {}"],
          },
        ),
      ).toEqual([true, true, true, true, false, false, false, false]);
    });

    it("returns true for comment lines added to or removed from JSONC, and false for one added to strict JSON or for a changed JSONC value", async () => {
      expect(
        await commentOnly(
          {
            path: "deno.jsonc",
            before: ["{", "  // a", '  "x": 1', "}"],
            after: ["{", "  // b", "  /* c */", '  "x": 1', "}"],
          },
          {
            path: "deno.json",
            before: ["{", "  // a", '  "x": 1', "}"],
            after: ["{", '  "x": 1', "}"],
          },
          {
            path: "package.json",
            before: ["{", '  "x": 1', "}"],
            after: ["{", "  // a", '  "x": 1', "}"],
          },
          {
            path: "settings.jsonc",
            before: ["{", "  // a", '  "x": 1', "}"],
            after: ["{", "  // a", '  "x": 2', "}"],
          },
        ),
      ).toEqual([true, true, false, false]);
    });

    it("returns false for a Rust change inside a raw string that holds comment markers", async () => {
      expect(
        await commentOnly({
          path: "text.rs",
          before: ['const T: &str = r#"a " // b"#;'],
          after: ['const T: &str = r#"a " // c"#;'],
        }),
      ).toEqual([false]);
    });

    it("returns false for a change to a Go directive or a cgo preamble, neither of which is a comment", async () => {
      expect(
        await commentOnly(
          {
            path: "main.go",
            before: ["//go:build linux", "", "package main"],
            after: ["//go:build darwin", "", "package main"],
          },
          {
            path: "math.go",
            before: ["package main", "", "// #include <math.h>", 'import "C"'],
            after: ["package main", "", "// #include <tgmath.h>", 'import "C"'],
          },
        ),
      ).toEqual([false, false]);
    });

    it("returns false for a change after a shell comment inside backticks, which ends at the closing backtick", async () => {
      expect(
        await commentOnly(
          {
            path: "run.sh",
            before: ["echo `echo a # b`; run 1"],
            after: ["echo `echo a # b`; run 2"],
          },
          {
            path: "note.sh",
            before: ["echo `echo a # b`; run 1"],
            after: ["echo `echo a # c`; run 1"],
          },
        ),
      ).toEqual([false, true]);
    });

    it("returns false for files whose changes alter code or whitespace", async () => {
      expect(
        await commentOnly(
          {
            path: "edited.ts",
            before: ["run(1); // same"],
            after: ["run(2); // same"],
          },
          {
            path: "swapped.ts",
            before: ["first();", "second();"],
            after: ["second();", "first();"],
          },
          { path: "glued.ts", before: ["return/**/x;"], after: ["returnx;"] },
          { path: "spaced.ts", before: ["f(/**/x);"], after: ["f( x);"] },
          { path: "added.ts", before: ["go();"], after: ["go(); // why"] },
          { path: "nul.ts", before: ["a(/**/);"], after: ["a(\0);"] },
          { path: "crlf.ts", before: ["x(); // a\r"], after: ["x(); // a"] },
          { path: "value.mk", before: ["X = a # c"], after: ["X = a"] },
          {
            path: "text.plist",
            before: ["<string>a", "<!-- note -->", "b</string>"],
            after: ["<string>a", "b</string>"],
          },
          {
            path: "text.xml",
            before: ["<a>x<!-- c -->y</a>"],
            after: ["<a>x y</a>"],
          },
          {
            path: "blank.ts",
            before: ["a();", "b();"],
            after: ["a();", "", "b();"],
          },
          { path: "trailing.ts", before: ["go();"], after: ["go();  "] },
          { path: "line-end.sh", before: ["run"], after: ["run\r"] },
          {
            path: "indent.py",
            before: ["if ready:", "    go()"],
            after: ["if ready:", "go()"],
          },
          // Git reads a `#` after leading white space as part of a pattern.
          { path: ".gitignore", before: ["dist/"], after: ["dist/", " #x"] },
        ),
      ).toEqual(Array(15).fill(false));
    });

    it("returns false when whitespace changes inside a multiline literal", async () => {
      expect(
        await commentOnly(
          {
            path: "blank.ts",
            before: ["const s = `", "a", "b", "`;"],
            after: ["const s = `", "a", "", "b", "`;"],
          },
          {
            path: "spaces.ts",
            before: ["const s = `", "a", "`;"],
            after: ["const s = `", "a  ", "`;"],
          },
          {
            path: "block.yaml",
            before: ["k: |", "  a", "  b"],
            after: ["k: |", "", "  a", "  b"],
          },
          {
            path: "heredoc.sh",
            before: ["cat <<EOF", "a", "$HOME", "EOF"],
            after: ["cat <<EOF", "a", "", "$HOME", "EOF"],
          },
        ),
      ).toEqual([false, false, false, false]);
    });

    it("returns false when a continuation or a shebang line changes", async () => {
      expect(
        await commentOnly(
          {
            path: "continued.sh",
            before: ["echo a \\", "  b"],
            after: ["echo a \\", "# note", "  b"],
          },
          {
            path: "continued.py",
            before: ["x = 1 + \\", "  2"],
            after: ["x = 1 + \\", "# note", "  2"],
          },
          {
            path: "crlf.py",
            before: ["x = 1 + \\\r", "  2\r"],
            after: ["x = 1 + \\\r", "# note\r", "  2\r"],
          },
          {
            path: "shebang.sh",
            before: ["#!/bin/sh", "run"],
            after: ["#!/bin/bash", "run"],
          },
          {
            path: "argument.sh",
            before: ["cmd --a=\\", "#b"],
            after: ["cmd --a=\\", "#c"],
          },
        ),
      ).toEqual([false, false, false, false, false]);
    });

    it("reads a backslash that ends a comment as part of the comment", async () => {
      expect(
        await commentOnly({
          path: "note.ts",
          before: ["go(); // note \\", "run(); // a"],
          after: ["go(); // note \\", "run(); // b"],
        }),
      ).toEqual([true]);
    });

    it("returns false when comment markers change what unchanged lines are", async () => {
      expect(
        await commentOnly(
          {
            path: "commented.ts",
            before: ["foo();"],
            after: ["/*", "foo();", "*/"],
          },
          {
            path: "uncommented.ts",
            before: ["/*", "foo();", "*/"],
            after: ["foo();"],
          },
          {
            path: "template.ts",
            before: ["const glob = `", "src/*.ts", "`;", "run(1);"],
            after: ["const glob = `", "src/*.ts", "`;", "run(2);"],
          },
        ),
      ).toEqual([false, false, false]);
    });

    it("returns false when a comment line is content in the language", async () => {
      expect(
        await commentOnly(
          {
            path: "scalar.yaml",
            before: ["k: a", "  b"],
            after: ["k: a", "  # c", "  b"],
          },
          {
            path: "strict.json",
            before: ["{", '  "a": 1', "}"],
            after: ["{", "  // note", '  "a": 1', "}"],
          },
        ),
      ).toEqual([false, false]);
    });

    it("returns true for YAML comment lines that are edited, or added or removed between values", async () => {
      // Every line that starts with `#` is a comment.
      const sources = [
        ["# a", "#", "k: 1", "  # indented", "j: 2", "# end"],
        ["k:", "# a", "  - x", "  # b", "  - y: z", "    # c", "    w: v"],
        ["- plain", "# a", "- - nested", "  # b", "  - entry"],
        ["run: |", "  go", "# a", "next: |+", "  text", "# b", "last: 1"],
        ["run: |+", "  text", "", " # a", "# b"],
        ["run: >-", "  go", "", "# a", "", "# b", "next: 1"],
        ["k: a", "", "# a", "", "j: b"],
        ["k: a # why", "# a", "j: b"],
        ["k: [", "  # a", "  x,", "  # b", "  y", "  # c", "]"],
        ["k: {a: b", "# a", ", c: d", "# b", "}"],
        ["? a", "# a", ": b"],
        ["a", "# a", "---", "b", "# b", "..."],
        ["k: &x !t", "  # a", "  value"],
        ["k: 'one", "  two'", "# a", "j: 1"],
        ["%YAML 1.2", "# a", "---", "# b", "k: 1"],
        ["k: one", "  two", "# a", "j: 1"],
        ["k: one", "  two # why", "# a", "j: 1"],
        ["a: 1", "b:", "  # a", "  d: 2"],
        ["k: a", "# a", "  # b", "j: 1"],
        ["run: |\r", "  go\r", "# a\r", "next: 1\r"],
      ];
      const files = sources.flatMap((lines): Side[] => {
        const without = lines.filter((line) => !/^\s*#/.test(line));
        return [
          { path: "added.yaml", before: without, after: lines },
          { path: "removed.yaml", before: lines, after: without },
        ];
      });
      files.push(
        {
          path: "edited.yaml",
          before: ["# a", "k: 1"],
          after: ["# b", "k: 1"],
        },
        {
          path: "moved.yml",
          before: ["steps:", "  # a", "  # b", "  - run: x"],
          after: ["steps:", "  # c", "  - run: x", "  # d"],
        },
        {
          path: "second.yml",
          before: ["k: |+", "  a", "# c", "", "j: 1"],
          after: ["k: |+", "  a", "# c", "# d", "", "# e", "j: 1"],
        },
      );
      const decided = await commentOnly(...files);

      expect(files.filter((_, index) => !decided[index])).toEqual([]);
    });

    it("returns false for a YAML comment line that ends a scalar early, and for a line that starts with `#` inside a scalar", async () => {
      // `at` is the index of the line that is added or removed.
      const sources = [
        { lines: ["k: a", "  # c", "  b"], at: 1 },
        { lines: ["k: a", "", "# c", "", "  b"], at: 2 },
        { lines: ["k: a", "  b", "  # c", "  d"], at: 2 },
        { lines: ["- a", "# c", "  b"], at: 1 },
        { lines: ["a", "# c", "b"], at: 1 },
        { lines: ["? a", "  # c", "  b", ": d"], at: 1 },
        { lines: ["k: [a", "# c", "b]"], at: 1 },
        { lines: ["k: [a", "b", "# c", "d]"], at: 2 },
        { lines: ["k: |", "    a", "  # c", "    b"], at: 2 },
        { lines: ["k: |", "# c", "  a"], at: 1 },
        { lines: ["k: |+", "  a", "# c", "", "j: 1"], at: 2 },
        { lines: ["k: |+", "  a", "# c", "", ""], at: 2 },
        { lines: ["k: >2+ # why", "  a", "# c", "", "j: 1"], at: 2 },
        { lines: ["k: |", "  a", "# c", "    ", "j: 1"], at: 2 },
        { lines: ["run: |", "  a", "  # c", "  b"], at: 2 },
        { lines: ["run: |", "  # c", "  a"], at: 1 },
        { lines: ["k: 'a", "  # c", "  b'"], at: 1 },
      ];
      const files = sources.flatMap(({ lines, at }): Side[] => {
        const without = lines.toSpliced(at, 1);
        return [
          { path: "added.yaml", before: without, after: lines },
          { path: "removed.yaml", before: lines, after: without },
        ];
      });
      files.push(
        {
          path: "script.yml",
          before: ["run: |", "  # a", "  go"],
          after: ["run: |", "  # b", "  go"],
        },
        {
          path: "value.yml",
          before: ["# a", "k: 1"],
          after: ["# b", "k: 2"],
        },
      );
      const decided = await commentOnly(...files);

      expect(files.filter((_, index) => decided[index])).toEqual([]);
    });

    it("returns false for a change to a YAML comment that cloud-init or Helm acts on, and true for one beside it", async () => {
      const acting: Side[] = [
        {
          path: "removed.yaml",
          before: ["#cloud-config", "k: 1"],
          after: ["k: 1"],
        },
        {
          path: "displaced.yaml",
          before: ["#cloud-config", "k: 1"],
          after: ["# a", "#cloud-config", "k: 1"],
        },
        {
          path: "kind.yaml",
          before: ["#cloud-config", "k: 1"],
          after: ["#cloud-config-archive", "k: 1"],
        },
        {
          path: "added.yaml",
          before: ["k: 1"],
          after: ["# {{ fail .x }}", "k: 1"],
        },
        {
          path: "edited.yaml",
          before: ["k: 1 # {{ .x }}"],
          after: ["k: 1 # {{ .y }}"],
        },
      ];
      const inert: Side[] = [
        {
          path: "beside.yaml",
          before: ["#cloud-config", "# a {{ .x }}", "k: 1"],
          after: ["#cloud-config", "# b {{ .x }}", "# c", "k: 1"],
        },
        {
          path: "workflow.yml",
          before: ["k: 1"],
          after: ["# ${{ github.ref }}", "k: 1"],
        },
      ];

      expect(await commentOnly(...acting, ...inert)).toEqual(
        [...acting.map(() => false), ...inert.map(() => true)],
      );
    });

    it("returns false for a comment that gives a YAML block scalar's last line its line break", () => {
      const decide = (before: string, after: string) =>
        commentOnlyFiles(
          [
            "diff --git a/a.yml b/a.yml",
            `index ${gitBlobName(before)}..${gitBlobName(after)}`,
            "--- a/a.yml",
            "+++ b/a.yml",
            "@@ -1 +1 @@",
            "-before",
            "+after",
            "",
          ].join("\n"),
          [{
            languages: sideLanguages("a.yml"),
            oldLines: () => contextLines("a.yml", before.split("\n")),
            newLines: () => contextLines("a.yml", after.split("\n")),
          }],
        );

      expect(decide("k: |\n  a", "k: |\n  a\n# c")).toEqual([false]);
      expect(decide("k: |\n  a\n", "k: |\n  a\n# c\n")).toEqual([true]);
      expect(decide("k: |+\n  a", "k: |+\n  a\n# c")).toEqual([false]);
      expect(decide("k: |-\n  a", "k: |-\n  a\n# c")).toEqual([true]);
      expect(decide("k: a", "k: a\n# c")).toEqual([true]);
    });

    it("returns false for languages whose highlighting marks no comments", async () => {
      expect(
        await commentOnly(
          { path: "README.md", before: ["<!-- a -->"], after: ["<!-- b -->"] },
          { path: "notes.txt", before: ["// a"], after: ["// b"] },
        ),
      ).toEqual([false, false]);
    });

    it("returns false for files whose headers record more than a content change", async () => {
      expect(
        await commentOnly(
          {
            path: "run.sh",
            header: ["old mode 100644", "new mode 100755"],
            before: ["# a"],
            after: ["# b"],
          },
          {
            path: "created.ts",
            header: ["new file mode 100644"],
            before: ["// a"],
            after: ["// b"],
          },
          { path: "note.ts", before: ["// a"], after: ["// b"] },
        ),
      ).toEqual([false, false, true]);
    });

    it("returns false for renamed files and files without the diff's complete sides", () => {
      const index = `index ${gitBlobName("// a\n")}..${gitBlobName("// b\n")}`;
      const comment = ["@@ -1 +1 @@", "-// a", "+// b"];
      const renamed = [
        "diff --git a/before.ts b/after.ts",
        "similarity index 90%",
        "rename from before.ts",
        "rename to after.ts",
        index,
        "--- a/before.ts",
        "+++ b/after.ts",
        ...comment,
        "",
      ].join("\n");
      const plain = (header: string) =>
        [
          "diff --git a/a.ts b/a.ts",
          header,
          "--- a/a.ts",
          "+++ b/a.ts",
          ...comment,
          "",
        ].join("\n");
      const sides = {
        languages: sideLanguages("a.ts"),
        oldLines: () => contextLines("a.ts", ["// a", ""]),
        newLines: () => contextLines("a.ts", ["// b", ""]),
      };

      expect(commentOnlyFiles("not a diff", [sides])).toEqual([]);
      expect(commentOnlyFiles(renamed, [sides])).toEqual([false]);
      expect(commentOnlyFiles(plain(index), [])).toEqual([false]);
      expect(commentOnlyFiles(plain(index), [{ languages: sides.languages }]))
        .toEqual([false]);
      expect(commentOnlyFiles(plain("index 1234567..89abcde"), [sides]))
        .toEqual([false]);
      expect(commentOnlyFiles(plain(index), [sides])).toEqual([true]);
      // Highlighting whose spans leave part of a line out.
      expect(commentOnlyFiles(plain(index), [{
        ...sides,
        oldLines: () => [{ text: "// a", spans: [] }, { text: "", spans: [] }],
      }])).toEqual([false]);
    });

    it("returns false when the hunks leave out part of the change", () => {
      // As `git diff -w` writes it: the reindented line is not in the hunk.
      const before = ["# c1", "if x:", "    a()", "b()", ""];
      const after = ["# c2", "if x:", "    a()", "    b()", ""];
      const diff = [
        "diff --git a/w.py b/w.py",
        `index ${gitBlobName(before.join("\n"))}..${
          gitBlobName(after.join("\n"))
        } 100644`,
        "--- a/w.py",
        "+++ b/w.py",
        "@@ -1,2 +1,2 @@",
        "-# c1",
        "+# c2",
        " if x:",
        "",
      ].join("\n");
      const rebuilt = ["# c2", "if x:", "    a()", "b()", ""];

      expect(commentOnlyFiles(diff, [{
        languages: sideLanguages("w.py"),
        oldLines: () => contextLines("w.py", before),
        newLines: () => contextLines("w.py", rebuilt),
      }])).toEqual([false]);
    });

    it("compares the byte order marks of the two sides", () => {
      // The complete sides hold their text without the mark.
      const diff = (before: string, after: string) =>
        [
          "diff --git a/a.ts b/a.ts",
          `index ${gitBlobName(`${before}\n`)}..${gitBlobName(`${after}\n`)}`,
          "--- a/a.ts",
          "+++ b/a.ts",
          "@@ -1 +1 @@",
          `-${before}`,
          `+${after}`,
          "",
        ].join("\n");
      const context = (before: string, after: string) => [{
        languages: sideLanguages("a.ts"),
        oldLines: () =>
          contextLines("a.ts", [before.replace("\uFEFF", ""), ""]),
        newLines: () => contextLines("a.ts", [after.replace("\uFEFF", ""), ""]),
      }];
      const both = ["\uFEFFrun(); // a", "\uFEFFrun(); // b"] as const;
      const removed = ["\uFEFFrun(); // a", "run(); // a"] as const;

      expect(commentOnlyFiles(diff(...both), context(...both))).toEqual([true]);
      expect(commentOnlyFiles(diff(...removed), context(...removed)))
        .toEqual([false]);
    });
  });
});
