/** Runs the batch CLI and its prompt loop against a disposable native deployment. */

import { expect } from "@std/expect";
import { fromFileUrl, join } from "@std/path";

import { CFC_ATOM_TYPE } from "@commonfabric/api/cfc";
import { describe, it } from "@commonfabric/test-support/test";

import { withDeployment } from "../../../row-client/conformance/mod.ts";
import {
  didFromDigest,
  encodeDelegation,
  fullScope,
  issueDelegation,
  SigningKey,
} from "../../../row-client/src/identity/mod.ts";
import { NAMES_RUNSC, runCfHarnessCli } from "../../test/support/on-linux.ts";
import {
  chatViewOfRequest,
  responsesBodyFromChatFixture,
} from "../../test/support/responses-fixture.ts";
import type { HarnessModelClient } from "../model/client.ts";

/** Supplies a real agent key and both single-link and two-link delegations. */
async function withRun(
  check: (run: {
    dir: string;
    address: string;
    deployment: string;
    issuer: string;
    invoke: (
      flags: string[],
      complete?: HarnessModelClient["complete"],
      env?: Record<string, string>,
    ) => Promise<{ code: number; stderr: string; stdout: string }>;
  }) => Promise<void>,
) {
  const middle = new SigningKey();
  await withDeployment(
    async ({ key, space, identity, withDirectory }) => {
      const dir = await Deno.makeTempDir();
      try {
        const seed = crypto.getRandomValues(new Uint8Array(32));
        const agent = new SigningKey(seed);
        const grant = {
          kind: "acts-for",
          scope: {
            ...fullScope,
            spaces: [didFromDigest(Uint8Array.fromHex(space))],
          },
          notBefore: BigInt(Date.now() - 1000),
          expires: BigInt(Date.now() + 60000),
        } as const;
        await Deno.writeFile(join(dir, "agent.key"), seed);
        const legacy = await crypto.subtle.generateKey("Ed25519", true, [
          "sign",
          "verify",
        ]);
        await Deno.writeFile(
          join(dir, "legacy.key"),
          new Uint8Array(
            await crypto.subtle.exportKey("pkcs8", legacy.privateKey),
          ),
        );
        for (
          const [name, from, to] of [
            ["direct", key, agent],
            ["first", key, middle],
            ["last", middle, agent],
          ] as const
        ) {
          await Deno.writeFile(
            join(dir, name),
            encodeDelegation(
              issueDelegation(from, { ...grant, delegate: to.did }),
            ),
          );
        }
        await withDirectory(async (url) => {
          const address = "cf://" + new URL(url).host + "/" +
            grant.scope.spaces[0] + "/~space";
          await check({
            dir,
            address,
            deployment: identity,
            issuer: key.did,
            async invoke(flags, complete, env) {
              let stderr = "", stdout = "";
              const code = await runCfHarnessCli([
                "--",
                "--model-provider",
                "openai-codex",
                "--prompt",
                "Inspect this space.",
                "--no-skill-catalog",
                "--no-docs-corpus",
                ...flags,
              ], {
                cwd: dir,
                env: { CF_HARNESS_HOME: dir, ...env },
                io: {
                  stdout: (text) => {
                    stdout += text;
                  },
                  stderr: (text) => {
                    stderr += text;
                  },
                },
                createModelClient({ credentialOwner }) {
                  if (!complete) throw new Error("Unexpected model startup");
                  return {
                    providerId: "openai-codex",
                    credentialOwner,
                    complete,
                  };
                },
              });
              return { code, stderr, stdout };
            },
          });
        });
      } finally {
        await Deno.remove(dir, { recursive: true });
      }
    },
    undefined,
    [middle],
  );
}

describe("delegated row prompts", () => {
  it("offers only described tools and commits and reads through a two-link chain", async () => {
    await withRun(async ({ address, deployment, issuer, invoke }) => {
      let step = 0;
      const result = await invoke([
        "--fabric-space",
        address,
        "--fabric-deployment",
        deployment,
        "--fabric-identity",
        "agent.key",
        "--fabric-delegation",
        "first",
        "--fabric-delegation",
        "last",
        "--max-confidentiality",
        JSON.stringify([issuer, { type: CFC_ATOM_TYPE.User, subject: issuer }]),
      ], ({ tools, transcript }) => {
        const names = tools.map((t) => t.toolId);
        expect(names).toContain("members");
        expect(names).toContain("branches");
        expect(tools.find((t) => t.toolId === "branch")).toMatchObject({
          effectClass: "write",
          inputSchema: { required: ["position"] },
        });
        for (
          const name of [
            "delete",
            "bash",
            "read_file",
            "run_pattern",
            "call_verb",
            "run_command",
            "list_commands",
          ]
        ) {
          expect(names).not.toContain(name);
        }
        const calls = [
          ["members", {}],
          ["bash", {}],
          ["branch", {}],
          ["branch", { position: [...new Uint8Array(8)] }],
          ["branches", {}],
        ] as const;
        const previous = transcript.filter((m) => m.role === "tool").at(-1);
        if (previous) {
          const data = JSON.parse(previous.content);
          if (step === 1 || step === 5) {
            expect(data.edits.length).toBeGreaterThan(0);
          }
          if (step === 2) expect(data.reason).toBe("unknown-tool");
          if (step === 3) expect(data.reason).toBe("invalid-argument");
          if (step === 4) expect(data.status).toBe("committed");
        }
        const call = calls[step++];
        return Promise.resolve({
          assistant: {
            role: "assistant",
            content: call ? "" : "Branch confirmed.",
            ...(call
              ? {
                toolCalls: [{
                  id: "call-" + step,
                  type: "function" as const,
                  function: {
                    name: call[0],
                    arguments: JSON.stringify(call[1]),
                  },
                }],
              }
              : {}),
          },
        });
      }, { CF_HARNESS_FABRIC_DELEGATION: "missing" });
      expect(result.code, result.stderr).toBe(0);
      expect(result.stdout).toContain("Branch confirmed.");
      expect(step).toBe(6);
    });
  });

  it("uses environment defaults and states an empty read bound at Open", async () => {
    await withRun(async ({ address, deployment, invoke }) => {
      const result = await invoke(
        ["--max-confidentiality", "[]"],
        ({ tools }) => {
          const names = tools.map((t) => t.toolId);
          expect(names).toContain("me");
          expect(names).not.toContain("members");
          return Promise.resolve({
            assistant: { role: "assistant", content: "Public only." },
          });
        },
        {
          CF_HARNESS_FABRIC_SPACE: address.replace("cf://", "http://"),
          CF_HARNESS_FABRIC_DEPLOYMENT: deployment,
          CF_HARNESS_FABRIC_IDENTITY: "agent.key",
          CF_HARNESS_FABRIC_DELEGATION: "direct",
        },
      );
      expect(result.code, result.stderr).toBe(0);
      expect(result.stdout).toContain("Public only.");
    });
  });

  it("launches main.ts with only the allowed root exports on the gateway wire", async () => {
    await withRun(async ({ address, deployment, dir }) => {
      const requests: ReturnType<typeof chatViewOfRequest>[] = [];
      await using gateway = Deno.serve({
        hostname: "127.0.0.1",
        port: 0,
        onListen() {},
      }, async (request) => {
        const body = await request.text();
        requests.push(chatViewOfRequest(JSON.parse(body)));
        const message = requests.length === 1
          ? {
            role: "assistant",
            content: "",
            tool_calls: [{
              id: "root-call",
              type: "function",
              function: { name: "add", arguments: '{"0":7}' },
            }],
          }
          : { role: "assistant", content: "Added." };
        return Response.json(responsesBodyFromChatFixture({
          choices: [{ index: 0, message }],
        }, body));
      });
      const run = await new Deno.Command(Deno.execPath(), {
        clearEnv: true,
        env: {
          ...NAMES_RUNSC,
          CF_HARNESS_HOME: dir,
          ...Object.fromEntries(
            ["HOME", "DENO_DIR", "DENO_COVERAGE_DIR"].flatMap((name) => {
              const value = Deno.env.get(name);
              return value ? [[name, value]] : [];
            }),
          ),
          CF_HARNESS_FABRIC_SPACE: address.replace("~space", "~root"),
          CF_HARNESS_FABRIC_DEPLOYMENT: deployment,
          CF_HARNESS_FABRIC_IDENTITY: join(dir, "agent.key"),
          CF_HARNESS_FABRIC_DELEGATION: join(dir, "direct"),
        },
        args: [
          "run",
          "--frozen",
          "--cached-only",
          "-A",
          fromFileUrl(new URL("../main.ts", import.meta.url)),
          "--workspace",
          dir,
          "--model-provider",
          "openai-compatible-gateway",
          "--gateway-base-url",
          "http://127.0.0.1:" + gateway.addr.port,
          "--gateway-auth-mode",
          "none",
          "--prompt",
          "Add seven.",
          "--allow-tool",
          "add",
          "--allow-tool",
          "bash",
        ],
      }).output();
      expect(run.code, new TextDecoder().decode(run.stderr)).toBe(0);
      expect(requests.map((request) => request.tools)).toEqual([["add"], [
        "add",
      ]]);
      const result = requests[1].messages.at(-1)!;
      expect(result.role).toBe("tool");
      expect(JSON.parse(result.content).status).toBe("committed");
    });
  });

  it("refuses conflicting or incomplete settings, PKCS#8 and unverified servers before model startup", async () => {
    await withRun(async ({ address, deployment, issuer, invoke }) => {
      const flags = [
        "--fabric-space",
        address,
        "--fabric-identity",
        "agent.key",
        "--fabric-delegation",
        "direct",
      ];
      const pin = ["--fabric-deployment", deployment];
      const refuse = async (args: string[], detail: string) => {
        const result = await invoke(args);
        expect(result.code).toBe(1);
        expect(result.stderr).toContain(detail);
      };
      await refuse([
        ...flags,
        ...pin,
        "--fabric-api-url",
        "https://example.org",
      ], "--fabric-api-url");
      await refuse(flags, "--fabric-deployment");
      await refuse([...flags.slice(0, 4), ...pin], "--fabric-delegation");
      await refuse([...flags.with(3, "legacy.key"), ...pin], "PKCS#8");
      await refuse(
        [...flags, "--fabric-deployment", issuer],
        "deployment DID mismatch",
      );
      await refuse(
        [...flags, ...pin, "--max-confidentiality", '["invalid"]'],
        "--max-confidentiality",
      );
      await refuse([
        ...flags,
        ...pin,
        "--max-confidentiality",
        JSON.stringify([{
          type: CFC_ATOM_TYPE.User,
          subject: issuer,
          anyOf: [],
        }]),
      ], "--max-confidentiality");
      await refuse(["--backend", "row", "run.json"], "--backend");
      await refuse(["--fabric-backend", "row"], "--fabric-backend");
      const paths: string[] = [];
      await using server = Deno.serve({
        hostname: "127.0.0.1",
        port: 0,
        onListen() {},
      }, (request) => {
        paths.push(new URL(request.url).pathname);
        return new Response(null, { status: 404 });
      });
      const absent = address.replace(/:\d+\//, ":" + server.addr.port + "/");
      await refuse(
        [...flags.with(1, absent), ...pin],
        "/.well-known/cf-server",
      );
      expect(paths).toEqual(["/.well-known/cf-server"]);
    });
  });
});
