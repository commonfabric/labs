import { expect } from "@std/expect";
import { fromFileUrl, join } from "@std/path";

import { runDenoCommandWithTemporaryLock } from "@commonfabric/test-support/isolated-deno";
import { describe, it } from "@commonfabric/test-support/test";

describe("test-order-tomorrow", () => {
  describe("as a tool of the dispatcher", () => {
    const root = fromFileUrl(new URL("..", import.meta.url));

    /**
     * Runs the tool with the permissions the workflow grants it, `args`,
     * and `env` on top of this process's environment.
     */
    function tool(args: string[], env: Record<string, string>) {
      return runDenoCommandWithTemporaryLock({
        root,
        args: (lock) => [
          "run",
          `--lock=${lock}`,
          "--unstable-lazy-dynamic-imports",
          "--allow-read=base,tasks",
          "--allow-env",
          "--allow-net=api.github.com",
          join(root, "tasks/ci.ts"),
          "test-order-tomorrow",
          ...args,
        ],
        env,
      });
    }

    it("exits with the status main() returns", async () => {
      const ref =
        "commonfabric/labs/.github/workflows/test-order-tomorrow.yml" +
        "@refs/heads/main";
      const cases: [string[], Record<string, string>][] = [
        [[], { GITHUB_SHA: "a".repeat(40), GITHUB_RUN_ID: "900" }],
        [["20261029"], {
          GITHUB_SHA: "",
          GITHUB_RUN_ID: "900",
          GITHUB_WORKFLOW_REF: ref,
        }],
      ];
      for (const [args, env] of cases) {
        const { code, stdout, stderr } = await tool(args, env);
        const said = new TextDecoder().decode(stderr);
        expect(code, said).toBe(2);
        expect(new TextDecoder().decode(stdout)).toBe("");
        expect(said).toContain("test-order-tomorrow takes a seed");
      }
    });
  });
});
