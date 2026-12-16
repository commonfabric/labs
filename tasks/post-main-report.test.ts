import { expect } from "@std/expect";
import { dirname, fromFileUrl, join } from "@std/path";
import { runDenoCommandWithTemporaryLock } from "@commonfabric/test-support/isolated-deno";
import { describe, it } from "@commonfabric/test-support/test";

describe("post-main-report", () => {
  describe("as a command-line program", () => {
    /**
     * Runs the script with `args` and the environment of this process,
     * less anything naming a token or a run, plus `extra`.
     */
    async function runScript(
      args: string[],
      extra: Record<string, string> = {},
    ) {
      const env = Deno.env.toObject();
      delete env.GITHUB_TOKEN;
      delete env.GITHUB_EVENT_PATH;
      delete env.MAIN_REPORT_RUN_ID;
      const root = fromFileUrl(new URL("..", import.meta.url));
      const { code, stdout, stderr } = await runDenoCommandWithTemporaryLock({
        root,
        args: (lockPath) => [
          "run",
          "--config",
          join(root, "deno.jsonc"),
          "--lock",
          lockPath,
          "--allow-env",
          "--allow-read",
          "--unstable-lazy-dynamic-imports",
          join(root, "tasks/ci.ts"),
          "main-report",
          ...args,
        ],
        clearEnv: true,
        env: { ...env, ...extra },
      });
      const decoder = new TextDecoder();
      return {
        code,
        stdout: decoder.decode(stdout),
        stderr: decoder.decode(stderr),
      };
    }

    it("exits 1 and says the token is required without one", async () => {
      const { code, stdout, stderr } = await runScript(["--dry-run"]);
      expect(code).toBe(1);
      expect(stderr).toContain("GITHUB_TOKEN is required.");
      expect(stdout).not.toContain("Nothing to report on");
    });

    it("exits 0 with a token where no event names a run", async () => {
      const { code, stdout, stderr } = await runScript(["--dry-run"], {
        GITHUB_TOKEN: "token",
      });
      expect(code).toBe(0);
      expect(stdout).toContain("Nothing to report on: no run in the event.");
      expect(stderr).not.toContain("GITHUB_TOKEN is required.");
    });
  });

  it("maps a change onto the type check under its workflow's permissions", async () => {
    // Packing a pull request's run asks the type check which groups the
    // change reaches, and that starts `deno info`. This test and every lane
    // hold every permission, so neither would notice the report's own run
    // lacking one; the run is repeated here under the workflow's flags.
    const root = new URL("..", import.meta.url);
    const workflow = await Deno.readTextFile(
      new URL(".github/workflows/pull-request-comments.yml", root),
    );
    const flags =
      /deno run --unstable-lazy-dynamic-imports ((?:--allow-\S+\s+)+)tasks\/ci\.ts main-report/
        .exec(workflow)?.[1]?.split(/\s+/).filter((flag) => flag !== "");
    expect(flags).toBeDefined();
    const config = fromFileUrl(new URL("deno.jsonc", root));
    const script = await Deno.makeTempFile({ suffix: ".ts" });
    try {
      await Deno.writeTextFile(
        script,
        `import { loadTopology } from "${
          new URL("tasks/test-topology.ts", root).href
        }";\n` +
          `const suites = await loadTopology(${
            JSON.stringify(dirname(config))
          });\n` +
          `const typecheck = suites.find((suite) => suite.id === "typecheck");\n` +
          `console.log(JSON.stringify(typecheck.unitsForChange(` +
          `new Set(["runtime/row-client/src/protocol/mod.ts"]))));\n`,
      );
      const run = await new Deno.Command(Deno.execPath(), {
        // The script sits outside the tree, so it names the tree's manifest
        // rather than finding it beside itself.
        args: [
          "run",
          `--config=${config}`,
          ...flags!,
          script,
        ],
        cwd: root,
        stdout: "piped",
        stderr: "piped",
      }).output();
      expect(run.success, new TextDecoder().decode(run.stderr)).toBe(true);
      expect(JSON.parse(new TextDecoder().decode(run.stdout))).toContain(
        "shell",
      );
    } finally {
      await Deno.remove(script);
    }
  });
});
