import { expect } from "@std/expect";
import { fromFileUrl, join } from "@std/path";

import {
  readDenoConfig,
  runDenoCommandWithTemporaryLock,
} from "@commonfabric/test-support/isolated-deno";
import { describe, it } from "@commonfabric/test-support/test";

describe("test-seed", () => {
  describe("as the task every package's tests call", () => {
    const root = fromFileUrl(new URL("..", import.meta.url));

    /**
     * Runs the command the root `test-seed` task names, with `args` and the
     * seed variable, against a copy of the lock file.
     */
    async function task(args: string[], seed: string) {
      const config = await readDenoConfig(join(root, "deno.jsonc"));
      const [deno, run, ...rest] = String(config.tasks["test-seed"])
        .split(" ");
      expect([deno, run]).toEqual(["deno", "run"]);
      return await runDenoCommandWithTemporaryLock({
        root,
        args: (lock) => ["run", `--lock=${lock}`, ...rest, ...args],
        env: { CF_TEST_SHUFFLE_SEED: seed },
      });
    }

    it("prints the seed alone, and the line naming it on the error stream", async () => {
      // A package's test task reads the seed through a command
      // substitution, which takes the standard output whole.
      const { code, stdout, stderr } = await task([], "12345");
      expect(code).toBe(0);
      expect(new TextDecoder().decode(stdout)).toBe("12345\n");
      expect(new TextDecoder().decode(stderr)).toBe(
        "Test order shuffled with seed 12345. " +
          "Set CF_TEST_SHUFFLE_SEED=12345 to run this order again.\n",
      );
    });

    it("prints nothing and exits 2 for an argument it does not know", async () => {
      const { code, stdout, stderr } = await task(["--today"], "12345");
      expect(code).toBe(2);
      expect(new TextDecoder().decode(stdout)).toBe("");
      expect(new TextDecoder().decode(stderr)).toContain(
        "test-seed takes no argument, or --tomorrow",
      );
    });
  });
});
