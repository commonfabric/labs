import { expect } from "@std/expect";
import { dirname, join } from "@std/path";

import { describe, it } from "@commonfabric/test-support/test";

import { compilerPath } from "./check-row-patterns.ts";
import {
  checkVersion,
  type Compared,
  compareRowPlans,
  type Difference,
  planChanges,
  report,
  versionFault,
  warnings,
} from "./compare-row-plans.ts";
import { REPO_ROOT } from "./pattern-files.ts";

const SHELF = `
import { pattern, type PatternState } from "@commonfabric/pattern-language";
export default pattern((s: PatternState<{ boxes: number }>) => ({
  boxes: s.boxes,
}));
`;

const LABELLED = `
import {
  type AnyOf,
  type Confidential,
  pattern,
  type PatternState,
  type RequiresIntegrity,
} from "@commonfabric/pattern-language";
type Person<S> = {
  type: "https://commonfabric.org/cfc/atom/User";
  subject: S;
};
type Readers = readonly [AnyOf<readonly [Person<"alice">, Person<"bob">]>];
interface State {
  secret: Confidential<number, Readers>;
  checked: RequiresIntegrity<number, "Approval">;
}
export default pattern((s: PatternState<State>) => ({ checked: s.checked }));
`;

/** Writes a pattern tree with one entry, and removes it after `use`. */
async function withTree(
  use: (root: string) => Promise<void>,
  source = SHELF,
) {
  const root = await Deno.makeTempDir();
  try {
    const main = join(root, "patterns/dev/shelf/main.ts");
    await Deno.mkdir(dirname(main), { recursive: true });
    await Deno.writeTextFile(main, source);
    await use(root);
  } finally {
    await Deno.remove(root, { recursive: true });
  }
}

/** Writes the compiler's version list, with `lines` between its brackets. */
async function writeList(root: string, lines: string[]) {
  const path = join(root, "runtime/core/compiler/src/version.rs");
  await Deno.mkdir(dirname(path), { recursive: true });
  await Deno.writeTextFile(
    path,
    ["const PLAN_CHANGES: &[&str] = &[", ...lines, "];", ""].join("\n"),
  );
}

/**
 * Writes a compiler that edits the source with the sed expression `edit`
 * before it compiles, which stands for a compiler that makes another plan of
 * the same source.
 */
async function editing(
  root: string,
  edit: string,
  compiler: string,
): Promise<string> {
  const program = join(root, "compiler.sh");
  await Deno.writeTextFile(
    program,
    `#!/bin/sh
set -e
copy=$(mktemp -d)
trap 'rm -r "$copy"' EXIT
shift
sed '${edit}' "$1" > "$copy/$(basename "$1")"
entry="$copy/$(basename "$1")"
shift
'${compiler}' --compile "$entry" "$@"
`,
    { mode: 0o755 },
  );
  return program;
}

const compared = (
  file: string,
  differences: Partial<Difference>[],
  more: Partial<Compared> = {},
): Compared => ({
  file,
  differences: differences.map((difference) => ({
    plan: "main.ts#Shelf",
    kind: "reads",
    urgent: false,
    part: "query",
    at: null,
    ...difference,
  })),
  refused: [],
  ...more,
});

const WRITERS = { kind: "writers", urgent: true, part: "handler" };

const looser = (part: string) => ({
  kind: "confidentiality relaxed",
  urgent: true,
  part,
});

describe("compare-row-plans", () => {
  describe("compareRowPlans()", () => {
    it("finds nothing between a compiler and itself", async () => {
      const compiler = await compilerPath();
      await withTree(async (root) => {
        const compilers = {
          before: compiler,
          after: compiler,
          comparer: compiler,
        };
        expect(await compareRowPlans(root, compilers)).toEqual([
          { file: "patterns/dev/shelf/main.ts", differences: [], refused: [] },
        ]);
      });
    });

    it("compares the entries of the language survey", async () => {
      const compiler = await compilerPath();
      await withTree(async (root) => {
        const survey = "base/pattern-language/survey";
        const write = async (file: string, source: string) => {
          const path = join(root, survey, file);
          await Deno.mkdir(dirname(path), { recursive: true });
          await Deno.writeTextFile(path, source);
        };
        await write("chat-extensions/note.tsx", SHELF);
        await write("chat-extensions/interfaces.ts", "export type A = 1;");
        await write("chat-extensions/NEEDS.md", "");
        await write("mixed-board/main.tsx", "refused");
        const after = await editing(root, "s/s.boxes/s.crates/", compiler);
        const compared = await compareRowPlans(root, {
          before: compiler,
          after,
          comparer: compiler,
        });
        expect(compared.map(({ file }) => file)).toEqual([
          `${survey}/chat-extensions/note.tsx`,
          "patterns/dev/shelf/main.ts",
        ]);
        for (const { failure } of compared) expect(failure).toContain("crates");
      });
    });

    it("lists what a compiler that makes another plan changed", async () => {
      const compiler = await compilerPath();
      await withTree(async (root) => {
        const after = await editing(root, "s/number/string/", compiler);
        const [shelf] = await compareRowPlans(root, {
          before: compiler,
          after,
          comparer: compiler,
        });
        const kinds = new Set(shelf.differences.map(({ kind }) => kind));
        expect(kinds).toEqual(new Set(["interface", "stored data"]));
        expect(shelf.differences.some(({ urgent }) => urgent)).toBe(false);
        expect(shelf.failure).toBeUndefined();
        expect(shelf.relocked).toBeUndefined();
      });
    });

    it("lists a label that became looser or tighter on either axis", async () => {
      const compiler = await compilerPath();
      await withTree(async (root) => {
        const changed = async (edit: string, direction: string) => {
          const edited = await editing(root, edit, compiler);
          const [before, after] = direction === "relaxed"
            ? [compiler, edited]
            : [edited, compiler];
          const compilers = { before, after, comparer: compiler };
          const [{ differences }] = await compareRowPlans(root, compilers);
          return differences.filter(({ kind }) => kind.endsWith(direction));
        };
        const readers = 's/Person<"bob">/Person<"bob">, Person<"carol">/';
        const checked = 's/RequiresIntegrity<number, "Approval">/number/';
        for (const direction of ["relaxed", "tightened"]) {
          const [reader] = await changed(readers, direction);
          expect(reader.kind).toBe(`confidentiality ${direction}`);
          expect(reader.urgent).toBe(direction === "relaxed");
          expect(reader.at).toMatch(/^field .*\.secret$/);
          const kinds = (await changed(checked, direction))
            .map(({ kind }) => kind);
          expect(new Set(kinds)).toEqual(new Set([`integrity ${direction}`]));
        }
      }, LABELLED);
    });

    it("keeps the diagnostic of a source that no longer compiles", async () => {
      const compiler = await compilerPath();
      await withTree(async (root) => {
        const after = await editing(root, "s/s.boxes/s.crates/", compiler);
        const [shelf] = await compareRowPlans(root, {
          before: compiler,
          after,
          comparer: compiler,
        });
        expect(shelf.failure).toContain("crates");
        expect(shelf.differences).toEqual([]);
      });
    });

    it("says where only another lock lets the source compile", async () => {
      const compiler = await compilerPath();
      await withTree(async (root) => {
        // Each label has a number in the lock, and this one goes away.
        const checked = 's/RequiresIntegrity<number, "Approval">/number/';
        const after = await editing(root, checked, compiler);
        const [shelf] = await compareRowPlans(root, {
          before: compiler,
          after,
          comparer: compiler,
        });
        expect(shelf.relocked).toContain("PLAN-11");
        expect(shelf.failure).toBeUndefined();
        const kinds = shelf.differences.filter(({ urgent }) => urgent)
          .map(({ kind }) => kind);
        expect(kinds).toContain("identifier retired");
        const names = "[identifier retired, integrity relaxed, refused]";
        expect(versionFault([], ["One."], [shelf])).toContain(
          `"One. ${names}"`,
        );
        expect(versionFault([], [`One. ${names}`], [shelf])).toBeUndefined();
      }, LABELLED);
    });

    it("compares the rest where the base compiler refuses one source", async () => {
      const compiler = await compilerPath();
      await withTree(async (root) => {
        const other = join(root, "patterns/dev/crate/main.ts");
        await Deno.mkdir(dirname(other), { recursive: true });
        await Deno.writeTextFile(other, SHELF.replaceAll("boxes", "lids"));
        const before = await editing(root, "s/s.boxes/s.crates/", compiler);
        const [crate, shelf] = await compareRowPlans(root, {
          before,
          after: compiler,
          comparer: compiler,
        });
        expect(crate).toEqual({
          file: "patterns/dev/crate/main.ts",
          differences: [],
          refused: [],
        });
        expect(shelf.uncompared).toContain("crates");
      });
    });

    it("fails where the base compiler refuses every source", async () => {
      const compiler = await compilerPath();
      await withTree(async (root) => {
        const before = await editing(root, "s/s.boxes/s.crates/", compiler);
        await expect(
          compareRowPlans(root, {
            before,
            after: compiler,
            comparer: compiler,
          }),
        ).rejects.toThrow("refuses every pattern");
      });
    });
  });

  describe("report()", () => {
    it("says that every plan is the same", () => {
      const text = report([compared("a/main.ts", [])], "abc");
      expect(text).toContain("Every plan is the same.");
      expect(text).not.toContain("|");
    });

    it("counts patterns and places, with a relaxed label before the rest", () => {
      const text = report([
        compared("a/main.ts", [{ at: "view shelf" }, {
          kind: "integrity relaxed",
          urgent: true,
          part: "caller",
          at: "export taste",
        }]),
        compared("b/main.ts", [{ at: "view x" }, { at: "view y" }]),
        compared("c/main.ts", []),
      ], "abc");
      expect(text).toContain("The plans of 2 differ.");
      expect(text).toContain("| **integrity relaxed** | caller | 1 | 1 |");
      expect(text).toContain("| reads | query | 2 | 3 |");
      expect(text.indexOf("integrity relaxed")).toBeLessThan(
        text.indexOf("| reads"),
      );
      expect(text).toContain(
        "- `a/main.ts`: main.ts#Shelf, export taste\n",
      );
    });

    it("does not count a refused pattern as one that differs", () => {
      const refused = compared("b/main.ts", [], { failure: "no" });
      const both = report([compared("a/main.ts", [{}]), refused], "abc");
      expect(both).toContain("The plans of 1 differ.");
      expect(both).toContain("A compiler or the verifier refused 1 more.");
      expect(report([refused], "abc")).not.toContain("Every plan is the same.");
    });

    it("says of code that it was not looked into, and where that is", () => {
      const text = report([
        compared("a/main.ts", [{ kind: "code", part: "page" }, {}]),
      ], "abc");
      expect(text).toContain("| code | page | 1 | 1 |");
      expect(text).toContain("did not look into it");
      expect(text).not.toContain("### code");
      expect(text.indexOf("| reads")).toBeLessThan(text.indexOf("| code"));
    });

    it("lists the first places of a kind and counts the others", () => {
      const places = Array.from(
        { length: 50 },
        (_, n) => ({ at: `view ${n}` }),
      );
      const text = report([compared("a/main.ts", places)], "abc", 20);
      expect(text).toContain("view 19\n");
      expect(text).not.toContain("view 20\n");
      expect(text).toContain("- and 30 more");
      expect(report([compared("a/main.ts", places)], "abc"))
        .toContain("view 49\n");
    });

    it("lists every place of an urgent kind", () => {
      const places = Array.from({ length: 50 }, (_, n) => ({
        kind: "writers",
        urgent: true,
        at: `view ${n}`,
      }));
      expect(report([compared("a/main.ts", places)], "abc", 20))
        .toContain("view 49\n");
    });
  });

  describe("warnings()", () => {
    it("returns nothing for differences that relax and refuse nothing", () => {
      expect(warnings([
        compared("a/main.ts", [{ kind: "confidentiality tightened" }]),
      ])).toEqual([]);
    });

    it("names the patterns of each relaxed label, failure and refusal", () => {
      const relaxed = {
        kind: "confidentiality relaxed",
        urgent: true,
        part: "floor",
      };
      expect(warnings([
        compared("a/main.ts", [relaxed, relaxed]),
        compared("b/main.ts", [relaxed]),
        compared("c/main.ts", [], { failure: "[D18] refused\nmore" }),
        compared("d/main.ts", [], {
          refused: [{ plan: "main.ts#Shelf", reason: "InvalidRule" }],
        }),
        compared("e/main.ts", [], { relocked: "[PLAN-11] lock" }),
        compared("f/main.ts", [], { uncompared: "[D18] refused" }),
      ])).toEqual([
        "confidentiality relaxed (floor) in 2 unchanged patterns: a/main.ts, b/main.ts",
        "installed plan refused in 1 unchanged pattern: d/main.ts",
        "not compared, refused by the base compiler in 1 unchanged pattern: f/main.ts",
        "refused by the new compiler in 1 unchanged pattern: c/main.ts",
        "refused with the lock of an installed pattern in 1 unchanged pattern: e/main.ts",
      ]);
    });
  });

  describe("planChanges()", () => {
    it("returns as many lines as the compiler's version says", async () => {
      const compiler = await compilerPath();
      await withTree(async (root) => {
        const out = join(root, "out");
        const entry = join(root, "patterns/dev/shelf/main.ts");
        const { success } = await new Deno.Command(compiler, {
          args: ["--compile", entry, "--out-dir", out],
        }).output();
        expect(success).toBe(true);
        const manifest = await Deno.readTextFile(join(out, "manifest.json"));
        expect(await planChanges(REPO_ROOT)).toHaveLength(
          JSON.parse(manifest).compilerVersion,
        );
      });
    });

    it("returns nothing for sources from before the list", async () => {
      await withTree(async (root) => {
        expect(await planChanges(root)).toEqual([]);
      });
    });

    it("returns each line, also one with quotes or brackets in it", async () => {
      await withTree(async (root) => {
        await writeList(root, ['    "One.",', '    "Two `a[0];` \\"b\\".",']);
        expect(await planChanges(root)).toEqual([
          "One.",
          'Two `a[0];` \\"b\\".',
        ]);
      });
    });

    it("refuses a list with anything but one string on each line", async () => {
      await withTree(async (root) => {
        for (
          const line of [
            '    // "Two.",',
            "    // Takes back a change.",
            '    "Two, \\',
            '    r#"Two."#,',
            '    "Two.", "Three.",',
            "",
          ]
        ) {
          await writeList(root, ['    "One.",', line]);
          await expect(planChanges(root)).rejects.toThrow("one string");
        }
      });
    });
  });

  describe("checkVersion()", () => {
    it("compares the lists of two trees", async () => {
      await withTree(async (base) => {
        await withTree(async (changed) => {
          const differ = [compared("a/main.ts", [{}])];
          await writeList(base, ['    "One.",']);
          await writeList(changed, ['    "One.",']);
          await expect(checkVersion(base, changed, differ)).rejects.toThrow(
            "no new version",
          );
          await writeList(changed, ['    "One.",', '    "Two.",']);
          await checkVersion(base, changed, differ);
          await expect(checkVersion(changed, base, [])).rejects.toThrow(
            'The line "Two."',
          );
        });
      });
    });
  });

  describe("versionFault()", () => {
    const differ = [compared("a/main.ts", [{}]), compared("b/main.ts", [])];
    const same = [compared("a/main.ts", [])];

    it("accepts a change of plans that adds a line", () => {
      expect(versionFault(["a"], ["a", "b"], differ)).toBeUndefined();
    });

    it("accepts a line where no pattern shows the change", () => {
      expect(versionFault(["a"], ["a", "b"], same)).toBeUndefined();
      expect(versionFault(["a"], ["a"], same)).toBeUndefined();
    });

    it("asks for a line where a plan differs and none was added", () => {
      expect(versionFault(["a"], ["a"], differ)).toContain(
        '    "<What changes.>",',
      );
    });

    it("asks for each effect that the new line does not name", () => {
      const entries = [
        compared("a/main.ts", [looser("floor"), WRITERS]),
        compared("b/main.ts", [looser("floor")], { failure: "refused" }),
      ];
      const all = "[confidentiality relaxed, refused, writers]";
      expect(versionFault([], ["One."], entries)?.split("\n").slice(1)).toEqual(
        [
          "- confidentiality relaxed: a/main.ts, b/main.ts",
          "- refused: b/main.ts",
          "- writers: a/main.ts",
          expect.stringContaining("use this as the last line"),
          `    "One. ${all}",`,
          expect.stringContaining("loosens a label of stored data"),
        ],
      );
      const partly = versionFault([], ["One. [writers]"], entries);
      expect(partly).not.toContain("- writers");
      expect(partly).toContain(`    "One. ${all}",`);
      const none = versionFault([], [], entries);
      expect(none).toContain("add this as the last line");
      expect(none).toContain(`    "<What changes.> ${all}",`);
      expect(versionFault([], [`One. ${all}`], entries)).toBeUndefined();
    });

    it("reads the effects at the end of every line that is added", () => {
      const entries = [compared("a/main.ts", [WRITERS], { relocked: "no" })];
      const lines = ["One. [writers]", "Two. [refused]"];
      expect(versionFault([], lines, entries)).toBeUndefined();
      expect(versionFault([], ["One. [writers]", "Two."], entries)).toContain(
        '    "Two. [refused]",',
      );
      for (
        const line of ["Other writers, not refused.", "[writers, refused] One."]
      ) {
        expect(versionFault([], [line], entries)).toContain("- writers");
      }
      const later = versionFault(lines, [...lines, "Three."], entries);
      expect(later).toContain('    "Three. [refused, writers]",');
    });

    it("asks to name a plan that only one compiler makes", () => {
      const entry = compared("a/main.ts", [
        { kind: "only on one side", urgent: true, part: "linked plan" },
      ]);
      expect(versionFault([], ["One."], [entry])).toContain(
        '    "One. [only on one side]",',
      );
    });

    it("lists the first five patterns of an effect", () => {
      const entries = [1, 2, 3, 4, 5, 6, 7].map((n) =>
        compared(`${n}.ts`, [WRITERS])
      );
      expect(versionFault([], ["One."], entries)).toContain(
        "- writers: 1.ts, 2.ts, 3.ts, 4.ts, 5.ts and 2 more\n",
      );
    });

    it("advises to wait only where a stored label is looser", () => {
      const integrity = { ...looser("floor"), kind: "integrity relaxed" };
      for (const difference of [looser("view"), integrity, WRITERS]) {
        const entry = compared("a/main.ts", [difference]);
        const fault = versionFault([], ["One."], [entry]);
        expect(fault).toContain("does not name");
        expect(fault).not.toContain("Do not merge");
      }
    });

    it("asks for no name of a stricter label", () => {
      const entry = compared("a/main.ts", [{
        kind: "confidentiality tightened",
      }]);
      expect(versionFault(["a"], ["a", "b"], [entry])).toBeUndefined();
    });

    it("asks for a line where a pattern or an earlier plan is refused", () => {
      for (
        const found of [
          { refused: [{ plan: "root", reason: "no such rule" }] },
          { failure: "main.ts:1:1 [LANG-1] refused" },
          { relocked: "main.ts:1:1 [PLAN-11] another lock" },
        ]
      ) {
        const refused = [{ ...compared("a/main.ts", []), ...found }];
        for (const after of [["a"], ["a", "b"]]) {
          expect(versionFault(["a"], after, refused)).toContain(
            "- refused: a/main.ts",
          );
        }
        expect(versionFault(["a"], ["a", "b [refused]"], refused))
          .toBeUndefined();
      }
    });

    it("does not ask where only the base compiler refuses a pattern", () => {
      const entry = { ...compared("a/main.ts", []), uncompared: "refused" };
      expect(versionFault(["a"], ["a"], [entry])).toBeUndefined();
    });

    it("names a line that is gone, changed or moved", () => {
      for (const after of [[], ["b"], ["b", "a"], ["b", "a", "c"]]) {
        expect(versionFault(["a"], after, same)).toContain('The line "a"');
      }
    });
  });
});
