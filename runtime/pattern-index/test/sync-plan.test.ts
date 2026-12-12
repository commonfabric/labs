import { expect } from "@std/expect";
import { dirname, fromFileUrl, join } from "@std/path";
import type { RepoSyncPlan } from "../src/repo-sync.ts";
import {
  afterAll,
  beforeAll,
  describe,
  it,
} from "@commonfabric/test-support/test";

const root = fromFileUrl(new URL("../../../", import.meta.url));
const entry = fromFileUrl(new URL("../sync-plan.ts", import.meta.url));
const decoder = new TextDecoder();

const FILES: Record<string, string> = {
  "patterns/counter/main.tsx": `/**
 * Counts clicks.
 *
 * @hashtags #Demo
 */
import { pattern } from "commonfabric";
import { start } from "./start.ts";

export default pattern<{ value: number }>(({ value }) => ({
  value,
  start,
}));
`,
  "patterns/counter/start.ts": `export const start = 0;\n`,
  "patterns/quiet/main.tsx": `import { pattern } from "commonfabric";

export default pattern<{ value: number }>(({ value }) => ({ value }));
`,
  "patterns/broken/main.tsx": `/** Never compiles. */
import { pattern } from "commonfabric";
import { missing } from "./missing.ts";

export default pattern<{ value: number }>(() => ({ missing }));
`,
  "patterns/dev/scratch.tsx": `/** Excluded. */
export default 1;
`,
  // The repository's record of moves where Labs keeps its own: the counter
  // folder was once the tally folder.
  "runtime/runner/src/pattern-key-moves.ts":
    `export const MOVED_PATTERN_KEYS = { "tally/": "counter/" };\n`,
  // A record of moves kept as JSON elsewhere: before that, it was one file.
  // Tables that would lose every move: a directory moved to a file, and an
  // empty path.
  "file-for-directory.json": JSON.stringify({ "tally/": "counter/main.tsx" }),
  "empty-path.json": JSON.stringify({ "": "counter/main.tsx" }),
  "list.json": JSON.stringify(["counter/main.tsx"]),
  "not-a-path.json": JSON.stringify({ "tally/": 3 }),
  "moves.json": JSON.stringify({
    "count.tsx": "tally/main.tsx",
    "tally/": "counter/",
  }),
};

/**
 * The plan entry at `index`, which the test expects compiled. When it did
 * not, the error carries the entry, with the reason the compile failed, and
 * what the plan step wrote to stderr: the test's process is the only place
 * either is seen.
 */
const compiledEntry = (plan: RepoSyncPlan, index: number, stderr: string) => {
  const entry = plan.entries[index];
  if (entry?.status !== "compiled") {
    throw new Error(
      `not compiled: ${JSON.stringify(entry)}\nplan stderr:\n${stderr}`,
    );
  }
  return entry;
};

/** Runs `git` in `cwd`, failing the test when it fails. */
const git = async (cwd: string, ...args: string[]) => {
  const { code, stderr } = await new Deno.Command("git", {
    cwd,
    args,
    stdout: "null",
    stderr: "piped",
  }).output();
  if (code !== 0) throw new Error(decoder.decode(stderr));
};

describe("sync-plan", () => {
  let repo: string;

  /**
   * Runs the plan step with the grants the action gives it, held to the
   * repository's lockfile as the action holds it. Without the lockfile, the
   * dependencies resolve to whatever the registry offers newest within their
   * ranges, and an unpinned release of a dependency then decides the outcome.
   */
  const runPlan = async (args: readonly string[]) => {
    const output = await new Deno.Command(Deno.execPath(), {
      cwd: repo,
      args: [
        "run",
        "--frozen",
        "--config",
        `${root}/deno.jsonc`,
        "--allow-read",
        "--allow-write",
        "--allow-env",
        "--allow-net",
        "--allow-ffi",
        "--allow-run=git",
        entry,
        ...args,
      ],
      stdout: "piped",
      stderr: "piped",
    }).output();
    return {
      code: output.code,
      stdout: decoder.decode(output.stdout),
      stderr: decoder.decode(output.stderr),
    };
  };

  beforeAll(async () => {
    repo = await Deno.makeTempDir({ prefix: "pattern-index-sync-plan-" });
    for (const [path, contents] of Object.entries(FILES)) {
      await Deno.mkdir(dirname(join(repo, path)), { recursive: true });
      await Deno.writeTextFile(join(repo, path), contents);
    }
    await git(repo, "init", "--quiet");
    await git(repo, "add", ".");
  });

  afterAll(async () => {
    await Deno.remove(repo, { recursive: true });
  });

  it("writes a plan recording each entry's outcome and every selected path", async () => {
    const output = await runPlan([
      "--repo-root",
      repo,
      "--program-root",
      "patterns",
      "--include",
      "patterns/**",
      "--exclude",
      "patterns/dev/**",
      "--out",
      `${repo}/plan.json`,
      "--summary",
      `${repo}/summary.md`,
    ]);

    expect(output.code).toBe(0);
    const plan: RepoSyncPlan = JSON.parse(
      await Deno.readTextFile(`${repo}/plan.json`),
    );
    expect(plan.selected).toEqual([
      "patterns/broken/main.tsx",
      "patterns/counter/main.tsx",
      "patterns/counter/start.ts",
      "patterns/quiet/main.tsx",
    ]);
    expect(plan.entries.map((planned) => [planned.path, planned.status]))
      .toEqual([
        ["patterns/broken/main.tsx", "failed"],
        ["patterns/counter/main.tsx", "compiled"],
        ["patterns/quiet/main.tsx", "undescribed"],
      ]);
    const counter = compiledEntry(plan, 1, output.stderr);
    expect(counter.request.description).toBe("Counts clicks.");
    expect(counter.request.hashtags).toEqual(["demo"]);
    // No `--moves-table`, so no moves, though the repository keeps a table.
    expect(counter.formerPaths).toBeUndefined();
    expect(await Deno.readTextFile(`${repo}/summary.md`)).toContain(
      "3 entries: 1 compiled, 1 without a description, 1 failed.",
    );
    // The plan keeps only the message; stderr keeps the failure's stack.
    expect(output.stderr).toMatch(
      /patterns\/broken\/main\.tsx failed:\n[^\n]*\n\s+at /,
    );
  });

  it("reads the record of moves `--moves-table` names, as JSON", async () => {
    const output = await runPlan([
      "--repo-root",
      repo,
      "--program-root",
      "patterns",
      "--include",
      "patterns/counter/**",
      "--moves-table",
      "moves.json",
      "--out",
      `${repo}/moved.json`,
    ]);
    expect(output.code).toBe(0);
    const plan: RepoSyncPlan = JSON.parse(
      await Deno.readTextFile(`${repo}/moved.json`),
    );
    const counter = compiledEntry(plan, 0, output.stderr);
    expect(counter.formerPaths).toEqual([
      "patterns/tally/main.tsx",
      "patterns/count.tsx",
    ]);
  });

  it("reads a record of moves kept as a module exporting MOVED_PATTERN_KEYS", async () => {
    const output = await runPlan([
      "--repo-root",
      repo,
      "--program-root",
      "patterns",
      "--include",
      "patterns/counter/**",
      "--moves-table",
      "runtime/runner/src/pattern-key-moves.ts",
      "--out",
      `${repo}/module-moved.json`,
    ]);
    expect(output.code).toBe(0);
    const plan: RepoSyncPlan = JSON.parse(
      await Deno.readTextFile(`${repo}/module-moved.json`),
    );
    const counter = compiledEntry(plan, 0, output.stderr);
    expect(counter.formerPaths).toEqual(["patterns/tally/main.tsx"]);
  });

  it("exits nonzero, writing no plan, when `--moves-table` names no file", async () => {
    const output = await runPlan([
      "--repo-root",
      repo,
      "--program-root",
      "patterns",
      "--include",
      "patterns/counter/**",
      "--moves-table",
      "no-such-moves.json",
      "--out",
      `${repo}/unmoved.json`,
    ]);
    expect(output.code).not.toBe(0);
    await expect(Deno.stat(`${repo}/unmoved.json`)).rejects.toThrow();
  });

  it("exits nonzero, writing no plan, when `--moves-table` names an empty path or an invalid table", async () => {
    for (
      const table of [
        "",
        "file-for-directory.json",
        "empty-path.json",
        "list.json",
        "not-a-path.json",
      ]
    ) {
      const output = await runPlan([
        "--repo-root",
        repo,
        "--program-root",
        "patterns",
        "--include",
        "patterns/counter/**",
        "--moves-table",
        table,
        "--out",
        `${repo}/invalid.json`,
      ]);
      expect(output.code).not.toBe(0);
      await expect(Deno.stat(`${repo}/invalid.json`)).rejects.toThrow();
    }
  });

  it("writes the same source hash and pattern id for the same source on a second run", async () => {
    // A sync skips an entry only when both match its head, so a compile that
    // varied between runs would republish every entry on every push.

    const ids = [];
    for (const out of ["first.json", "second.json"]) {
      const output = await runPlan([
        "--repo-root",
        repo,
        "--program-root",
        "patterns",
        "--include",
        "patterns/counter/**",
        "--out",
        `${repo}/${out}`,
      ]);
      expect(output.code).toBe(0);
      const plan: RepoSyncPlan = JSON.parse(
        await Deno.readTextFile(`${repo}/${out}`),
      );
      const counter = compiledEntry(plan, 0, output.stderr);
      ids.push([counter.sourceHash, counter.request.patternId]);
    }
    expect(ids[1]).toEqual(ids[0]);
  });

  it("exits nonzero, writing no plan, when the repository root is not a git checkout", async () => {
    const elsewhere = await Deno.makeTempDir({
      prefix: "pattern-index-sync-plan-",
    });
    try {
      const output = await runPlan([
        "--repo-root",
        elsewhere,
        "--program-root",
        ".",
        "--include",
        "**",
        "--out",
        `${elsewhere}/plan.json`,
      ]);
      expect(output.code).not.toBe(0);
      expect(output.stderr).toContain("git ls-files failed");
      await expect(Deno.stat(`${elsewhere}/plan.json`)).rejects.toThrow();
    } finally {
      await Deno.remove(elsewhere, { recursive: true });
    }
  });

  it("exits 2 without --program-root or --out", async () => {
    const output = await runPlan(["--include", "patterns/**"]);

    expect(output.code).toBe(2);
    expect(output.stderr).toContain("are required");
  });

  it("exits 2 without --include", async () => {
    const output = await runPlan([
      "--program-root",
      "patterns",
      "--out",
      `${repo}/unused.json`,
    ]);

    expect(output.code).toBe(2);
    expect(output.stderr).toContain("at least one --include");
  });
});
