import { expect } from "@std/expect";
import { fromFileUrl, join } from "@std/path";

import { describe, it } from "@commonfabric/test-support/test";
import { runDenoCommandWithTemporaryLock } from "@commonfabric/test-support/isolated-deno";

describe("test-selection-publish", () => {
  describe("as a program", () => {
    it("exits 2 with its usage for arguments it does not understand", async () => {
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
          "publish",
          "--days",
          "0",
        ],
      });
      expect(code).toBe(2);
      expect(new TextDecoder().decode(stdout)).toBe("");
      expect(new TextDecoder().decode(stderr)).toContain(
        "usage: test-selection-publish",
      );
    });
  });
});
