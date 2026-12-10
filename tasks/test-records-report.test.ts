import { expect } from "@std/expect";
import * as path from "@std/path";

import { runDenoCommandWithTemporaryLock } from "@commonfabric/test-support/isolated-deno";
import { describe, it } from "@commonfabric/test-support/test";

const ROOT = path.fromFileUrl(new URL("..", import.meta.url));

describe("test-records-report", () => {
  describe("as a program", () => {
    it("exits with the status a malformed command line earns", async () => {
      const run = async (args: string[]) => {
        const output = await runDenoCommandWithTemporaryLock({
          root: ROOT,
          args: (lockPath) => [
            "run",
            "--config",
            path.join(ROOT, "deno.jsonc"),
            "--lock",
            lockPath,
            "--allow-read",
            "--allow-env",
            "--unstable-lazy-dynamic-imports",
            path.join(ROOT, "tasks/ci.ts"),
            "records-report",
            ...args,
          ],
        });
        return {
          code: output.code,
          err: new TextDecoder().decode(output.stderr),
        };
      };
      const unknown = await run(["--mystery"]);
      expect(unknown.code).toBe(2);
      expect(unknown.err).toContain("unknown flag --mystery");
      const zeroDays = await run(["--days", "0"]);
      expect(zeroDays.code).toBe(2);
      expect(zeroDays.err).toContain("--days takes a positive integer");
      expect(zeroDays.err).not.toContain("unknown flag");
    });
  });
});
