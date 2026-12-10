import { expect } from "@std/expect";
import * as path from "@std/path";
import { describe, it } from "@commonfabric/test-support/test";

/** The head commit the run that wrote a payload tested. */
const TESTED = "a".repeat(40);

describe("post-coverage-comment as a program", () => {
  // The Pull Request Comments workflow reads the script's exit code, which
  // only running it as a program states. It is started through
  // `Deno.execPath()`, since a coverage profile one Deno version writes
  // cannot be reported by another, and with `--frozen` so that the spawn
  // resolves the checked-in dependency graph. Neither run reaches GitHub:
  // one stops before reading anything, and the other has no payload.

  /** Runs the script with `env` added to its environment. */
  async function program(env: Record<string, string>) {
    const dir = await Deno.makeTempDir({ prefix: "coverage-comment-program-" });
    try {
      const { code, stdout, stderr } = await new Deno.Command(Deno.execPath(), {
        args: [
          "run",
          "--frozen",
          "--allow-net",
          "--allow-env",
          "--allow-read",
          "--unstable-lazy-dynamic-imports",
          "tasks/ci.ts",
          "coverage-comment",
        ],
        cwd: new URL("../", import.meta.url),
        env: {
          HEAD_SHA: TESTED,
          COVERAGE_COMMENT_FILE: path.join(dir, "coverage-comment.json"),
          ...env,
        },
      }).output();
      const decoder = new TextDecoder();
      return {
        code,
        stdout: decoder.decode(stdout),
        stderr: decoder.decode(stderr),
      };
    } finally {
      await Deno.remove(dir, { recursive: true });
    }
  }

  it("fails a run given no token, naming the variable", async () => {
    const { code, stdout, stderr } = await program({ GITHUB_TOKEN: "" });
    expect(code).toBe(1);
    expect(stdout).toBe("");
    expect(stderr).toContain("`GITHUB_TOKEN` is required.");
  });

  it("succeeds for a run given a token and no payload to post", async () => {
    const { code, stdout, stderr } = await program({ GITHUB_TOKEN: "token" });
    expect(code).toBe(0);
    expect(stdout).toMatch(/^No .*coverage-comment\.json present/);
    expect(stderr).not.toContain("GITHUB_TOKEN");
  });
});
