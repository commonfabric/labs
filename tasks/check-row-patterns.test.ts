import { expect } from "@std/expect";
import { dirname, join } from "@std/path";

import { describe, it } from "@commonfabric/test-support/test";

import { checkRowPatterns, rowImports } from "./check-row-patterns.ts";
import {
  dependencyLayerOf,
  packageDirOf,
  ROW_PATTERNS_DIR,
} from "./package-layout.ts";
import {
  collectAllPatternFiles,
  collectPatternFiles,
  collectRowPatternFiles,
  isPatternSource,
  REPO_ROOT,
} from "./pattern-files.ts";
import { collectPathsByScope } from "./typecheck.ts";

describe("check-row-patterns", () => {
  const lunch = "patterns/apps/lunch-poll/main.tsx";
  const home = "patterns/system/home/main.tsx";

  describe("collectRowPatternFiles()", () => {
    it("keeps the two compilers' source sets disjoint", async () => {
      const legacy = await collectAllPatternFiles(REPO_ROOT);
      const rewrites = await collectRowPatternFiles(REPO_ROOT);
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
      expect(groups.get(ROW_PATTERNS_DIR)).toContain(ROW_PATTERNS_DIR);
    });
  });

  describe("rowImports()", () => {
    it("reports a reverse import even through a type-only re-export", () => {
      expect(() =>
        rowImports(home, 'export type { X } from "../../apps/a.ts";')
      )
        .toThrow("later category");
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
      } finally {
        await Deno.remove(root, { recursive: true });
      }
    });

    it("reports authoring errors before attempting native compilation", async () => {
      const root = await Deno.makeTempDir();
      try {
        const dir = join(root, ROW_PATTERNS_DIR, "dev");
        await Deno.mkdir(dir, { recursive: true });
        await Deno.writeTextFile(
          join(dir, "main.ts"),
          'const count: number = "one";',
        );
        await expect(checkRowPatterns(root)).rejects.toThrow("TS2322");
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
            "base/pattern-language/fidelity/fabrichat/probes/flow.tsx",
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
