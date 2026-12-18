import { expect } from "@std/expect";
import { fromFileUrl, join } from "@std/path";
import { parse as parseYaml } from "@std/yaml";

import {
  type KeyToolDeps,
  MINT_RUN_TITLE,
  requestCommand,
} from "@commonfabric/ci/records-key";
import { runDenoCommandWithTemporaryLock } from "@commonfabric/test-support/isolated-deno";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";
import { LABS_KEY_BROKER } from "./test-records-config.ts";

describe("test-records-key", () => {
  const root = fromFileUrl(new URL("..", import.meta.url));
  let home: string;

  beforeEach(async () => {
    home = await Deno.makeTempDir({ prefix: "test-records-key-tool-" });
  });

  afterEach(async () => {
    await Deno.remove(home, { recursive: true });
  });

  describe("requestCommand()", () => {
    /** The text of the minting workflow the key tool dispatches. */
    function mintWorkflow(): Promise<string> {
      return Deno.readTextFile(
        fromFileUrl(
          new URL(
            "../.github/workflows/test-records-mint.yml",
            import.meta.url,
          ),
        ),
      );
    }

    it("sends the inputs the minting workflow takes", async () => {
      // GitHub refuses a dispatch naming an input the workflow does not
      // declare, or leaving out one it requires, so the two have to agree.
      let inputs: string[] = [];
      const deps: KeyToolDeps = {
        broker: LABS_KEY_BROKER,
        env: (name) => name === "XDG_CONFIG_HOME" ? home : undefined,
        fetchImpl: (input, init) => {
          if (String(input).endsWith("/user")) {
            return Promise.resolve(Response.json({ login: "octocat" }));
          }
          inputs = Object.keys(JSON.parse(String(init?.body)).inputs);
          return Promise.resolve(Response.json({ workflow_run_id: 42 }));
        },
        githubTokens: () =>
          Promise.resolve([{ source: "GH_TOKEN", token: "gh-token" }]),
        pause: () => Promise.reject(new Error("nothing is watched")),
      };

      await requestCommand(deps);

      const { on } = parseYaml(await mintWorkflow()) as {
        on: {
          workflow_dispatch: { inputs: Record<string, { required: boolean }> };
        };
      };
      const declared = on.workflow_dispatch.inputs;
      expect(inputs.sort()).toEqual(Object.keys(declared).sort());
      // A person filling them in by hand leaves nothing to a default.
      expect(Object.values(declared).every(({ required }) => required))
        .toBe(true);
    });

    it("finds the workflow running one login's mints one at a time", async () => {
      // A mint that revokes every key must not run beside one that
      // would make a key after it, and the revocation must reach the
      // script that mints.
      const text = await mintWorkflow();
      const workflow = parseYaml(text) as {
        concurrency: Record<string, unknown>;
      };
      // Waiting runs queue in order rather than a newer one cancelling
      // the one before it.
      expect(workflow.concurrency).toEqual({
        group: "test-records-mint-${{ inputs.username }}",
        "cancel-in-progress": false,
        queue: "max",
      });
      for (const input of ["certificate", "username", "revoke"]) {
        expect(text).toContain(
          `MINT_${input.toUpperCase()}: \${{ inputs.${input} }}`,
        );
      }
      // The key tool finds a run started in a browser by its name.
      expect(text).toContain(
        `\nrun-name: ${MINT_RUN_TITLE}\${{ inputs.username }}\n`,
      );
    });
  });

  describe("as a tool of the dispatcher", () => {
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
        "usage: deno task test-records-key <setup [--rotate] [--everywhere]|request|collect|uninstall>",
      );

      const ran = await tool(["uninstall"]);
      expect(ran.code, ran.stderr).toBe(0);
      expect(ran.stdout).toContain(
        "Nothing to remove; this workstation was not recording.",
      );
    });

    it("uninstalls what this and earlier versions installed", async () => {
      const files = [
        "commonfabric/test-records-key.json",
        "commonfabric/test-records-pending-identity.json",
        "commonfabric/test-records-identity.json",
        "common-fabric/test-records-key.json",
        "common-fabric/test-records-identity.json",
      ];
      await Deno.mkdir(join(home, "commonfabric"));
      await Deno.mkdir(join(home, "common-fabric"));
      for (const file of files) await Deno.writeTextFile(join(home, file), "");

      const ran = await tool(["uninstall"]);
      expect(ran.code, ran.stderr).toBe(0);
      const left = [...Deno.readDirSync(home)].map((entry) => entry.name);
      expect(left).not.toContain("commonfabric");
      expect(left).not.toContain("common-fabric");
    });
  });
});
