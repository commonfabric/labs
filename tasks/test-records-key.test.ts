import { expect } from "@std/expect";
import { fromFileUrl, join } from "@std/path";

import { runDenoCommandWithTemporaryLock } from "@commonfabric/test-support/isolated-deno";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

describe("test-records-key", () => {
  describe("as a tool of the dispatcher", () => {
    const root = fromFileUrl(new URL("..", import.meta.url));
    let home: string;

    beforeEach(async () => {
      home = await Deno.makeTempDir({ prefix: "test-records-key-tool-" });
    });

    afterEach(async () => {
      await Deno.remove(home, { recursive: true });
    });

    /**
     * Runs the tool with the permissions `deno task test-records-key`
     * grants it, `args`, and a configuration directory of its own.
     */
    async function tool(args: string[]) {
      const { code, stdout, stderr } = await runDenoCommandWithTemporaryLock({
        root,
        args: (lock) => [
          "run",
          `--lock=${lock}`,
          "--unstable-lazy-dynamic-imports",
          "--allow-read",
          "--allow-write",
          "--allow-env",
          "--allow-net",
          "--allow-run=gh",
          join(root, "tasks/ci.ts"),
          "test-records-key",
          ...args,
        ],
        env: { XDG_CONFIG_HOME: home, HOME: home },
      });
      const decoder = new TextDecoder();
      return {
        code,
        stdout: decoder.decode(stdout),
        stderr: decoder.decode(stderr),
      };
    }

    it("exits with the status main() returns for its arguments", async () => {
      const refused = await tool(["wat"]);
      expect(refused.code).toBe(2);
      expect(refused.stdout).toBe("");
      expect(refused.stderr).toContain(
        "usage: deno task test-records-key <setup [--rotate]|request|collect|uninstall>",
      );

      const ran = await tool(["uninstall"]);
      expect(ran.code, ran.stderr).toBe(0);
      expect(ran.stdout).toContain(
        "Nothing to remove; this workstation was not recording.",
      );
    });
  });
});
