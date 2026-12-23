import { expect } from "@std/expect";
import { dirname, join } from "@std/path";

import { describe, it } from "@commonfabric/test-support/test";

import { compilerPath } from "./check-row-patterns.ts";
import {
  type Compared,
  compareRowPlans,
  type Difference,
  report,
  warnings,
} from "./compare-row-plans.ts";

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
    part: "query",
    at: null,
    ...difference,
  })),
  refused: [],
  ...more,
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
        expect(shelf.failure).toBeUndefined();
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

    it("fails where the base compiler refuses its own source", async () => {
      const compiler = await compilerPath();
      await withTree(async (root) => {
        const before = await editing(root, "s/s.boxes/s.crates/", compiler);
        await expect(
          compareRowPlans(root, {
            before,
            after: compiler,
            comparer: compiler,
          }),
        ).rejects.toThrow("crates");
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

    it("leaves out the places of a plan that differs only in its code", () => {
      const text = report([
        compared("a/main.ts", [{ kind: "generated code only", part: "plan" }]),
      ], "abc");
      expect(text).toContain("| generated code only | plan | 1 | 1 |");
      expect(text).not.toContain("### generated code only");
    });

    it("lists the first places of a kind and counts the others", () => {
      const places = Array.from(
        { length: 50 },
        (_, n) => ({ at: `view ${n}` }),
      );
      const text = report([compared("a/main.ts", places)], "abc");
      expect(text).toContain("view 19\n");
      expect(text).not.toContain("view 20\n");
      expect(text).toContain("- and 30 more");
    });
  });

  describe("warnings()", () => {
    it("returns nothing for differences that relax and refuse nothing", () => {
      expect(warnings([
        compared("a/main.ts", [{ kind: "confidentiality tightened" }]),
      ])).toEqual([]);
    });

    it("names the patterns of each relaxed label, failure and refusal", () => {
      const relaxed = { kind: "confidentiality relaxed", part: "floor" };
      expect(warnings([
        compared("a/main.ts", [relaxed, relaxed]),
        compared("b/main.ts", [relaxed]),
        compared("c/main.ts", [], { failure: "[D18] refused\nmore" }),
        compared("d/main.ts", [], {
          refused: [{ plan: "main.ts#Shelf", reason: "InvalidRule" }],
        }),
      ])).toEqual([
        "confidentiality relaxed (floor) in 2 unchanged patterns: a/main.ts, b/main.ts",
        "no longer compiles in 1 unchanged pattern: c/main.ts",
        "installed plan refused in 1 unchanged pattern: d/main.ts",
      ]);
    });
  });
});
