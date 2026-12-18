import { expect } from "@std/expect";
import { fromFileUrl, join, relative } from "@std/path";
import { describe, it } from "@commonfabric/test-support/test";
import { runDenoCommandWithTemporaryLock } from "@commonfabric/test-support/isolated-deno";

const root = fromFileUrl(new URL("../../../../", import.meta.url));
const caller = join(root, "skills");

async function invoke(target: string, args: string[], input = "") {
  const result = await runDenoCommandWithTemporaryLock({
    root,
    env: {
      TOPICS_LABS_ROOT: relative(caller, target),
      CF_AGENT_NAME: "redirect test",
      INIT_CWD: caller,
    },
    args: (lock) => [
      "eval",
      "--frozen",
      "--lock",
      lock,
      `const child = new Deno.Command(Deno.execPath(), {
        args: ${
        JSON.stringify([
          "run",
          "--unstable-lazy-dynamic-imports",
          "--frozen",
          "--lock",
          lock,
          "--config",
          join(root, "deno.jsonc"),
          "--allow-all",
          join(root, "patterns/apps/topics/tools/launcher.ts"),
          ...args,
        ])
      },
        stdin: "piped", stdout: "inherit", stderr: "inherit",
      }).spawn();
      const writer = child.stdin.getWriter();
      await writer.write(new TextEncoder().encode(${JSON.stringify(input)}));
      await writer.close();
      Deno.exit((await child.status).code);`,
    ],
  });
  return {
    code: result.code,
    stdout: new TextDecoder().decode(result.stdout),
    stderr: new TextDecoder().decode(result.stderr),
  };
}

describe("launcher", () => {
  it("passes arguments, input, environment, output, and exit status to the selected task", async () => {
    const dir = await Deno.makeTempDir({ prefix: "topics target " });
    try {
      await Deno.writeTextFile(
        join(dir, "deno.json"),
        JSON.stringify({
          lock: false,
          tasks: { topics: "deno run --allow-env target.ts" },
        }),
      );
      await Deno.writeTextFile(
        join(dir, "target.ts"),
        `
const input = await new Response(Deno.stdin.readable).text();
console.log(JSON.stringify({args: Deno.args, input, redirect: Deno.env.get("TOPICS_LABS_ROOT"), agent: Deno.env.get("CF_AGENT_NAME"), original: Deno.env.get("INIT_CWD")}));
console.error("target stderr");
Deno.exit(7);
`,
      );
      const result = await invoke(dir, ["comment", "top/42", "a b"], "hello\n");
      expect(result.code).toBe(7);
      expect(JSON.parse(result.stdout)).toEqual({
        args: ["comment", "top/42", "a b"],
        input: "hello\n",
        redirect: "",
        agent: "redirect test",
        original: Deno.realPathSync(caller),
      });
      expect(result.stderr).toContain("target stderr");
    } finally {
      await Deno.remove(dir, { recursive: true });
    }
  });

  it("fails when the selected checkout does not exist", async () => {
    const dir = await Deno.makeTempDir();
    try {
      const result = await invoke(join(dir, "missing"), ["--help"]);
      expect(result.code).not.toBe(0);
      expect(result.stderr).toContain("TOPICS_LABS_ROOT");
    } finally {
      await Deno.remove(dir, { recursive: true });
    }
  });
});
