import { expect } from "@std/expect";
import { RUN_PALETTES, RunColors } from "./run-colors.ts";
import { describe, it } from "@commonfabric/test-support/test";

const CFS_MAIN = "cfs · Tests (fast) on main @ 5a0a73c";
const RUNS: readonly [string, string][] = [
  ["1", CFS_MAIN],
  ["2", "cfs · Tests (fast) on main @ 62fd498"],
  ["3", "cfs PR #11531 · Tests (fast) @ 62fd498"],
  ["4", "labs · CI on main @ 0123456"],
  ["5", "labs PR #12 · CI @ 0123456"],
  ["6", "weaver · Build on main @ abcdef0"],
];

/** Returns the palette index and generation each of `runs` claims, in turn, from `colors`. */
function claimAll(colors: RunColors, runs: readonly (readonly [string, string])[]): [number, number][] {
  return runs.map(([id, title]) => {
    const { color, generation } = colors.claim(id, title);
    return [colors.palette.indexOf(color), generation];
  });
}

/** Returns the WCAG contrast ratio between two `#rrggbb` colors. */
function contrast(a: string, b: string): number {
  const luminance = (hex: string) => {
    const [r, g, b] = [1, 3, 5].map((i) => {
      const v = parseInt(hex.slice(i, i + 2), 16) / 255;
      return v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4;
    });
    return 0.2126 * r + 0.7152 * g + 0.0722 * b;
  };
  const [light, dark] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (light + 0.05) / (dark + 0.05);
}

/** Returns `count` runs of five repositories, with IDs from 100. */
function crowd(count: number): [string, string][] {
  return Array.from({ length: count }, (_, i) => [String(100 + i), `repo${i % 5} · W on main @ ${i}`]);
}

describe("run-colors", () => {
  describe("RUN_PALETTES", () => {
    it("holds 34 different colors for each theme, the neutral ones last", () => {
      for (const palette of [RUN_PALETTES.dark, RUN_PALETTES.light]) {
        expect(new Set(palette).size).toBe(34);
      }
      expect(RUN_PALETTES.dark.slice(32)).toEqual(["#ffffff", "#898989"]);
      expect(RUN_PALETTES.light.slice(32)).toEqual(["#000000", "#828282"]);
    });

    it("holds only colors with at least 3:1 contrast against the board of their theme, but for one just short of it", () => {
      // The boards are the `--surface` colors of the dashboard's themes.

      expect(RUN_PALETTES.dark.filter((color) => contrast(color, "#16181d") < 3)).toEqual([]);
      expect(RUN_PALETTES.light.filter((color) => contrast(color, "#ffffff") < 3)).toEqual(["#aa9500"]);
      expect(contrast("#aa9500", "#ffffff")).toBeGreaterThan(2.99);
      expect(RUN_PALETTES.dark.filter((color) => contrast(color, "#ffffff") < 3).length).toBeGreaterThan(0);
    });
  });

  describe("RunColors", () => {
    // The expected colors are those of the method's reference implementation,
    // which cibar's tests expect too, so that the two agree.

    describe("instance members", () => {
      describe("palette", () => {
        it("returns the palette it was constructed with", () => {
          expect(new RunColors(RUN_PALETTES.light).palette).toBe(RUN_PALETTES.light);
        });
      });

      describe("claim()", () => {
        it("returns the colors the reference implementation gives on the dark board", () => {
          expect(claimAll(new RunColors(RUN_PALETTES.dark), RUNS))
            .toEqual([[12, 0], [4, 0], [29, 0], [10, 0], [17, 0], [33, 0]]);
        });

        it("returns the colors the reference implementation gives on the light board", () => {
          expect(claimAll(new RunColors(RUN_PALETTES.light), RUNS))
            .toEqual([[12, 0], [28, 0], [21, 0], [26, 0], [17, 0], [33, 0]]);
        });

        it("returns the same color for a run however often it is claimed, whatever title it is given", () => {
          const colors = new RunColors(RUN_PALETTES.dark);
          const first = colors.claim("1", CFS_MAIN);
          colors.claim("2", CFS_MAIN);

          expect(colors.claim("1", "something else")).toEqual(first);
        });

        it("returns different colors for two runs with the same title", () => {
          const colors = new RunColors(RUN_PALETTES.dark);

          expect(colors.claim("1", CFS_MAIN)).not.toEqual(colors.claim("2", CFS_MAIN));
        });

        it("returns two blues for runs of one workflow and a green for a run of another repository", () => {
          // On the dark board, runs 1 and 2 take #95caff and #0095ff, two
          // blues, and run 4 takes #008000, a green.

          const colors = new RunColors(RUN_PALETTES.dark);
          const [first, sibling, , stranger] = RUNS.map(([id, title]) => colors.claim(id, title).color);

          expect([first, sibling, stranger]).toEqual(["#95caff", "#0095ff", "#008000"]);
        });

        it("returns generation 0 until every color is held, then generation 1", () => {
          const colors = new RunColors(RUN_PALETTES.dark);
          const claimed = claimAll(colors, crowd(36));

          expect(claimed.slice(0, 34).every(([, generation]) => generation === 0)).toBe(true);
          expect(new Set(claimed.slice(0, 34).map(([index]) => index)).size).toBe(34);
          expect(claimed.slice(34)).toEqual([[13, 1], [1, 1]]);
        });

        it("returns the reference implementation's generation 1 color on the light board", () => {
          expect(claimAll(new RunColors(RUN_PALETTES.light), crowd(36))[35]).toEqual([17, 1]);
        });

        it("returns a different color and generation for every run on a crowded board", () => {
          const colors = new RunColors(RUN_PALETTES.light);
          const claimed = claimAll(colors, crowd(110)).map(([index, generation]) => `${index}/${generation}`);

          expect(new Set(claimed).size).toBe(110);
          expect(claimed.filter((key) => key.endsWith("/3")).length).toBe(8);
          expect(claimed.slice(-3)).toEqual(["11/3", "20/3", "0/3"]);
        });
      });

      describe("release()", () => {
        it("frees a run's color for the next run to claim", () => {
          const colors = new RunColors(RUN_PALETTES.dark);
          claimAll(colors, RUNS);

          colors.release("2");
          expect(claimAll(colors, [["7", "cfs · Tests (fast) on main @ 1111111"]])).toEqual([[4, 0]]);
        });

        it("frees a generation 0 color before generation 1 is used again", () => {
          const colors = new RunColors(RUN_PALETTES.dark);
          claimAll(colors, crowd(35));

          colors.release("110");
          expect(colors.claim("200", "repo0 · W on main @ 200").generation).toBe(0);
          expect(colors.claim("201", "repo0 · W on main @ 201").generation).toBe(1);
        });
      });

      describe("update()", () => {
        it("claims colors for new runs in the order GitHub numbered them", () => {
          const updated = new RunColors(RUN_PALETTES.dark);
          const claimed = new RunColors(RUN_PALETTES.dark);
          claimed.claim("9", CFS_MAIN);
          claimed.claim("10", RUNS[1][1]);

          updated.update([{ id: "10", title: RUNS[1][1] }, { id: "9", title: CFS_MAIN }]);
          expect([updated.color("9"), updated.color("10")]).toEqual([claimed.color("9"), claimed.color("10")]);
          const reversed = new RunColors(RUN_PALETTES.dark);
          reversed.claim("10", RUNS[1][1]);
          reversed.claim("9", CFS_MAIN);
          expect(updated.color("9")).not.toEqual(reversed.color("9"));
        });

        it("releases the runs it is not given and keeps the others' colors", () => {
          const colors = new RunColors(RUN_PALETTES.dark);
          colors.update(RUNS.map(([id, title]) => ({ id, title })));
          const kept = colors.color("3");

          colors.update([{ id: "3", title: RUNS[2][1] }]);
          expect(colors.color("3")).toEqual(kept);
          expect(() => colors.color("1")).toThrow("run 1 has no color");
        });
      });

      describe("color()", () => {
        it("returns the color a run holds", () => {
          const colors = new RunColors(RUN_PALETTES.dark);
          const held = colors.claim("1", CFS_MAIN);

          expect(colors.color("1")).toEqual(held);
        });

        it("throws for a run that holds no color", () => {
          expect(() => new RunColors(RUN_PALETTES.dark).color("1")).toThrow("run 1 has no color");
        });
      });
    });

    describe("static members", () => {
      describe("ink()", () => {
        it("returns black for a light color and white for a dark one", () => {
          expect(["#ffffff", "#ffdf80", "#898989", "#0095ff", "#0055ff", "#000000"].map(RunColors.ink))
            .toEqual(["#000000", "#000000", "#000000", "#000000", "#ffffff", "#ffffff"]);
        });
      });

      describe("ownColor()", () => {
        it("returns the CIELAB color the reference implementation gives", () => {
          const expected: [string, number[]][] = [
            [CFS_MAIN, [74.493142, 4.006814, -39.222457]],
            ["cfs PR #11531 · Tests (fast) @ 62fd498", [44.251903, 39.401951, -5.152041]],
            ["labs · CI on main @ 0123456", [45.359373, -37.275473, 26.788412]],
            ["é😀 x", [46.224067, 37.240549, -20.733759]],
            ["😀 x", [62.949015, 2.248779, -41.190283]],
            ["", [60.504283, 39.633445, -0.201618]],
          ];
          for (const [title, lab] of expected) {
            const own = RunColors.ownColor(title);
            lab.forEach((value, i) => expect(own[i]).toBeCloseTo(value, 5));
          }
        });

        it("returns a different color when only the case of a word differs", () => {
          expect(RunColors.ownColor("CFS · CI")).not.toEqual(RunColors.ownColor("cfs · CI"));
        });

        it("returns the same color however the words are spaced", () => {
          expect(RunColors.ownColor("cfs \t·  CI ")).toEqual(RunColors.ownColor("cfs · CI"));
          expect(RunColors.ownColor("cfs · C I")).not.toEqual(RunColors.ownColor("cfs · CI"));
        });
      });
    });
  });
});
