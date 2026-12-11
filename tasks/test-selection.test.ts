import { expect } from "@std/expect";
import { parse as parseJsonc } from "@std/jsonc";
import { fromFileUrl, join } from "@std/path";

import { describe, it } from "@commonfabric/test-support/test";
import { runDenoCommandWithTemporaryLock } from "@commonfabric/test-support/isolated-deno";
import { deriveDials, dialTable } from "@commonfabric/ci/selection/policy";
import { LABS } from "./ci-repository.ts";

describe("test-selection", () => {
  describe("as a program", () => {
    /**
     * Runs the root `test-selection` task's command with `args` after it,
     * as `deno task test-selection` does, against a copy of the lockfile.
     */
    async function run(
      ...args: string[]
    ): Promise<{ code: number; out: string; err: string }> {
      const root = fromFileUrl(new URL("..", import.meta.url));
      const config = join(root, "deno.jsonc");
      const { tasks } = parseJsonc(await Deno.readTextFile(config)) as {
        tasks: Record<string, string>;
      };
      const [deno, subcommand, ...rest] = tasks["test-selection"]!.split(" ");
      expect([deno, subcommand]).toEqual(["deno", "run"]);
      const { code, stdout, stderr } = await runDenoCommandWithTemporaryLock({
        root,
        args: (lockPath) => [
          "run",
          "--config",
          config,
          "--lock",
          lockPath,
          "--no-prompt",
          ...rest,
          ...args,
        ],
      });
      const decoder = new TextDecoder();
      return {
        code,
        out: decoder.decode(stdout),
        err: decoder.decode(stderr),
      };
    }

    it("exits with the usage code and says why on a mode it does not have", async () => {
      const result = await run("wat");
      expect(result.code).toBe(2);
      expect(result.err).toContain("unknown mode wat");
      expect(result.out).toBe("");
    });

    it("exits 0 having printed the dials", async () => {
      const result = await run("dials");
      expect(result.code).toBe(0);
      expect(result.out).toContain(
        dialTable(deriveDials(LABS.dials), LABS.coverage.excluded)[0]!.name,
      );
      expect(result.err).not.toContain("unknown mode");
    });

    it("exits with the usage code when the explain mode names no identity", async () => {
      const result = await run("explain");
      expect(result.code).toBe(2);
      expect(result.err).toContain("explain <identity>");
      expect(result.out).toBe("");
    });
  });
});
