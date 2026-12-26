import { expect } from "@std/expect";
import { dirname, join } from "@std/path";

import { describe, it } from "@commonfabric/test-support/test";

import {
  checkRowPatterns,
  planDirectory,
  rowImports,
} from "./check-row-patterns.ts";
import {
  dependencyLayerOf,
  packageDirOf,
  ROW_PATTERNS_DIR,
} from "./package-layout.ts";
import {
  collectAllPatternFiles,
  collectPatternFiles,
  collectRowFiles,
  isPatternSource,
  REPO_ROOT,
} from "./pattern-files.ts";
import { checkGroup, collectPathsByScope } from "./typecheck.ts";

describe("check-row-patterns", () => {
  const lunch = "patterns/apps/lunch-poll/main.tsx";
  const home = "patterns/system/home/main.tsx";

  it("keeps the requested directory and rejects misspelled options", () => {
    expect(planDirectory([])).toBeUndefined();
    expect(planDirectory(["--out", "."])).toBe(Deno.cwd());
    expect(() => planDirectory(["--otu", "."])).toThrow("--otu");
    expect(() => planDirectory(["--out"])).toThrow("--out needs a directory");
  });

  describe("collectRowFiles()", () => {
    it("keeps the two compilers' source sets disjoint", async () => {
      const legacy = await collectAllPatternFiles(REPO_ROOT);
      const { sources: rewrites } = await collectRowFiles(REPO_ROOT);
      expect(legacy.some((file) => file.startsWith("patterns-legacy/"))).toBe(
        false,
      );
      expect(legacy.some((file) => file.startsWith(ROW_PATTERNS_DIR + "/")))
        .toBe(false);
      expect(rewrites).toContain(lunch);
      expect(rewrites).toContain("patterns/system/home/model.ts");
      expect(rewrites.every((file) => !isPatternSource(file))).toBe(true);
      expect(await collectPatternFiles(join(REPO_ROOT, ROW_PATTERNS_DIR)))
        .toEqual([]);
    });

    it("includes the row root in the last dependency layer and the workspace check", async () => {
      expect(packageDirOf(home)).toBe(ROW_PATTERNS_DIR);
      expect(dependencyLayerOf(ROW_PATTERNS_DIR)).toBe(
        dependencyLayerOf("patterns"),
      );
      const groups = await collectPathsByScope(REPO_ROOT);
      expect(groups.has(ROW_PATTERNS_DIR)).toBe(true);
      expect(groups.get(ROW_PATTERNS_DIR)).not.toContain(home);
    });
  });

  describe("rowImports()", () => {
    it("reports a reverse import even through a type-only re-export", () => {
      expect(() =>
        rowImports(home, 'export type { X } from "../../apps/a.ts";')
      )
        .toThrow("later category");
    });

    it("checks test imports against the same category order", () => {
      const test = "patterns/system/home/main.test.tsx";
      const helper =
        'import { test } from "@commonfabric/pattern-language/test";';
      expect(rowImports(test, helper)).toEqual([]);
      expect(() => rowImports(home, helper)).toThrow("external module");
      expect(() => rowImports(test, 'import "../../apps/a.ts";')).toThrow(
        "later category",
      );
    });

    it("rejects unknown categories and paths outside the rewrite tree", () => {
      expect(() => rowImports("patterns/other/main.ts", "")).toThrow(
        "category",
      );
      expect(() =>
        rowImports(lunch, 'import "../../../patterns-legacy/system/a.ts";')
      )
        .toThrow("category");
    });
  });

  describe("checkRowPatterns()", () => {
    it("compiles an application with a system dependency", async () => {
      const root = await Deno.makeTempDir();
      try {
        const entry = "patterns/apps/bakery/main.ts";
        const helper = "patterns/system/measure.ts";
        for (const file of [entry, helper]) {
          await Deno.mkdir(dirname(join(root, file)), { recursive: true });
        }
        await Deno.writeTextFile(
          join(root, helper),
          "export function dozen(n: number) { return n * 12; }",
        );
        await Deno.writeTextFile(
          join(root, entry),
          `
          import { pattern, type PatternState } from "@commonfabric/pattern-language";
          import { dozen } from "../../system/measure.ts";
          export const Bakery = pattern((s: PatternState<{ boxes: number }>) => ({
            count: dozen(s.boxes),
          }));
        `,
        );
        expect(await checkRowPatterns(root)).toEqual([entry]);
        const out = join(root, "out");
        expect(await checkRowPatterns(root, out)).toEqual([entry]);
        const manifest = join(out, entry, "manifest.json");
        expect(JSON.parse(await Deno.readTextFile(manifest)).root.plan)
          .toBe("root.plan");
      } finally {
        await Deno.remove(root, { recursive: true });
      }
    });

    it("reports the native diagnostic for a mistyped initializer", async () => {
      const root = await Deno.makeTempDir();
      try {
        const dir = join(root, ROW_PATTERNS_DIR, "dev");
        await Deno.mkdir(dir, { recursive: true });
        await Deno.writeTextFile(
          join(dir, "main.ts"),
          'const count: number = "one";',
        );
        await expect(checkRowPatterns(root)).rejects.toThrow("[Type error]");
      } finally {
        await Deno.remove(root, { recursive: true });
      }
    });

    it("compiles scenarios even when no entry imports them", async () => {
      const root = await Deno.makeTempDir();
      try {
        const dir = join(root, ROW_PATTERNS_DIR, "dev");
        await Deno.mkdir(dir, { recursive: true });
        await Deno.writeTextFile(
          join(dir, "main.ts"),
          `
          import { pattern, type PatternState } from "@commonfabric/pattern-language";
          export default pattern((s: PatternState<{ boxes: number }>) => ({ boxes: s.boxes }));
        `,
        );
        await Deno.writeTextFile(
          join(dir, "boxes.test.ts"),
          `
          import { test } from "@commonfabric/pattern-language/test";
          import Bakery from "./main.ts";
          export const boxes = test("reads the box count", (t) => {
            const owner: number = t.owner("Ada");
            const bakery = Bakery({ boxes: 2 });
            return [owner.sees(bakery.boxes, 2)];
          });
        `,
        );
        await expect(checkRowPatterns(root)).rejects.toThrow("[LIFE-78]");
      } finally {
        await Deno.remove(root, { recursive: true });
      }
    });

    it("keeps a guest error out of native compilation", async () => {
      const root = await Deno.makeTempDir();
      try {
        const dir = join(root, ROW_PATTERNS_DIR, "dev");
        await Deno.mkdir(dir, { recursive: true });
        await Deno.writeTextFile(join(dir, "guest.js"), "");
        await Deno.writeTextFile(
          join(dir, "guest.ts"),
          `import type { PatternState } from "@commonfabric/pattern-language";
          export type State = PatternState<{ boxes: number }>;
          const n: number = "bad";`,
        );
        await Deno.writeTextFile(
          join(dir, "main.ts"),
          `
          import { pattern, type PatternState } from "@commonfabric/pattern-language";
          export default pattern((s: PatternState<{ boxes: number }>) => ({ boxes: s.boxes }));
        `,
        );
        expect(await checkRowPatterns(root)).toEqual(["patterns/dev/main.ts"]);
        const paths = (await collectPathsByScope(root)).get(ROW_PATTERNS_DIR)!;
        const result = await checkGroup(
          ROW_PATTERNS_DIR,
          paths,
          false,
          Deno.execPath(),
          root,
        );
        expect(result.success).toBe(false);
        expect(result.output).toContain("TS2322");
        expect(result.output).not.toContain("TS2307");
        expect(result.output).toContain("guest.ts");
        expect(result.output).not.toContain("main.ts");
      } finally {
        await Deno.remove(root, { recursive: true });
      }
    });

    it("reports the native flow refusal for a private count written publicly", async () => {
      const root = await Deno.makeTempDir();
      try {
        const dir = join(root, ROW_PATTERNS_DIR, "dev");
        await Deno.mkdir(dir, { recursive: true });
        await Deno.copyFile(
          join(
            REPO_ROOT,
            "base/pattern-language/fabrichat/probes/flow.tsx",
          ),
          join(dir, "main.tsx"),
        );
        await expect(checkRowPatterns(root)).rejects.toThrow("[D18]");
      } finally {
        await Deno.remove(root, { recursive: true });
      }
    });

    it("type-checks and verifies the workload entries and their linked plans", async () => {
      const entries = await checkRowPatterns();
      for (
        const file of [
          lunch,
          home,
          "patterns/system/fabrichat/main.tsx",
          "patterns/system/home-protocols/main.tsx",
          "patterns/apps/topics/main.ts",
          "patterns/apps/topics/ui.tsx",
        ]
      ) expect(entries).toContain(file);
      expect(entries).not.toContain("patterns/system/home/cards.tsx");
    });
  });
});
