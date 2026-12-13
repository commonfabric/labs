/** Exercises the harness against a native directory with a local issuer journal. */

import { expect } from "@std/expect";
import { fromFileUrl } from "@std/path";

import {
  decodeRows,
  decodeSpaceMessage,
  encodeSpaceMessage,
  FrameWriter,
  genesisSigningBytes,
  spaceArguments,
  spaceVerbs,
} from "@commonfabric/row-client/protocol";
import { describe, it } from "@commonfabric/test-support/test";

import { receive } from "../../../row-client/conformance/matrix.ts";
import { withServer } from "../../../row-client/integration/browser.ts";
import { buildFixture } from "../../../row-client/scripts/native-fixture.ts";
import {
  authenticateSocket,
  sessionSocket,
} from "../../../row-client/src/host/transport.ts";
import {
  fullScope,
  issueDelegation,
  parseDid,
  SigningKey,
} from "../../../row-client/src/identity/mod.ts";
import { startCommandHost } from "../../test/support/command-host.ts";
import { directPromptSlotBindingFor } from "../../test/support/prompt-slot-binding.ts";
import { ScriptedSandbox } from "../../test/support/tools-small-context.ts";
import { COMMAND_RUN_ID_HEADER } from "../loom-commands.ts";
import { CfHarnessPromptLoop } from "../prompt-loop.ts";
import { verifyAgentSession } from "./delegation.ts";
import {
  connectRowAdapter,
  deriveToolCallEventId,
  type RowObservation,
  type RowTool,
} from "./mod.ts";
import { openSession } from "./session.ts";

/** Installs the conformance root and enables the stock server's delegation provider. */
async function withDirectory(
  issuer: SigningKey,
  run: (url: string, identity: string) => Promise<void>,
) {
  const dir = await Deno.makeTempDir();
  try {
    const { fixture, server } = await buildFixture(
      dir,
      fromFileUrl(
        new URL("../../../core/server/tests/driver.rs", import.meta.url),
      ),
    );
    const installed = await new Deno.Command(fixture, { cwd: dir }).output();
    expect(installed.success).toBe(true);
    const seed = crypto.getRandomValues(new Uint8Array(32));
    const identity = new SigningKey(seed).did;
    const peer = new SigningKey().did;
    await Deno.mkdir(dir + "/public");
    await Deno.writeFile(dir + "/seed", seed, { mode: 0o600 });
    await Deno.writeFile(
      dir + "/pair",
      crypto.getRandomValues(new Uint8Array(32)),
      { mode: 0o600 },
    );
    await Deno.writeTextFile(dir + "/revocations", "[]");
    await Deno.writeTextFile(
      dir + "/creation.json",
      JSON.stringify({
        creators: { [issuer.did]: 1 },
        plans: ["root.plan"],
        invitation_lifetime_ms: 60000,
      }),
    );
    await Deno.writeTextFile(
      dir + "/server.json",
      JSON.stringify({
        listen: "127.0.0.1:0",
        server: identity,
        principals: [issuer.did],
        static_dir: dir + "/public",
        spaces: [],
        plans_dir: dir,
        known_peers: { [peer]: "127.0.0.1:0" },
        peer_secrets: { [peer]: dir + "/pair" },
        peer_homes: [{
          issuer: issuer.did,
          peer,
          generation: 0,
          journal: dir + "/revocations",
        }],
      }),
    );

    await withServer(
      server,
      ["--compile-mode", "in-process", dir + "/server.json"],
      (host) => run("http://" + host, identity),
      { CF_ROW_SIGNING_SEED_FILE: dir + "/seed" },
    );
  } finally {
    await Deno.remove(dir, { recursive: true });
  }
}

/** Creates a space whose only member is the issuer. */
async function create(url: string, identity: string, key: SigningKey) {
  const owner = await sessionSocket(url, identity);
  const closed = Promise.withResolvers<void>();
  owner.onclose = () => closed.resolve();
  try {
    await authenticateSocket(owner, { identity, key });
    const signer = new SigningKey();
    const genesis = {
      space: parseDid(signer.did)!.toHex(),
      firstOwner: parseDid(key.did)!.toHex(),
      createdAtMs: BigInt(Date.now()),
      root: "01".repeat(32),
    };
    owner.send(encodeSpaceMessage({
      kind: "create",
      requestId: 1,
      genesis: {
        ...genesis,
        signature: signer.sign(genesisSigningBytes(genesis)).toHex(),
      },
    }));
    const reply = decodeSpaceMessage(await receive(owner));
    if (reply.kind !== "created" || reply.result.kind !== "created") {
      throw new Error("Space creation refused");
    }
    return { space: signer.did, entity: "~space" } as const;
  } finally {
    owner.close();
    await closed.promise;
  }
}

/** Restricts an agent to the issuer's space and records every observed receipt. */
function delegate(
  issuer: SigningKey,
  key: SigningKey,
  target: Awaited<ReturnType<typeof create>>,
) {
  const start = BigInt(Date.now());
  const link = issueDelegation(issuer, {
    kind: "acts-for",
    delegate: key.did,
    scope: { ...fullScope, spaces: [target.space], further: false },
    notBefore: start,
    expires: start + 10000n,
  });
  const agent = {
    key,
    directory: target,
    delegationChain: [link],
    readBound: [issuer.did],
  };
  const ids: string[] = [];
  const policy: RowObservation = {
    ceiling: [issuer.did],
    label(observation) {
      if (observation.kind === "verb") {
        ids.push(observation.outcome.clientEventId);
      }
      return { confidentiality: [issuer.did] };
    },
  };
  return { agent, link, ids, policy };
}

type Adapter = Awaited<ReturnType<typeof connectRowAdapter>>;

/** Maps the fixture's record inputs to the harness command catalog. */
function command(tool: RowTool) {
  if (tool.input.kind !== "record") throw new Error("Expected a record");
  const fields = tool.input.fields;
  return {
    id: tool.name,
    effect: tool.toolClass,
    inputs: {
      type: "object",
      properties: Object.fromEntries(fields.map((field) => {
        if (field.type.kind !== "scalar" || field.type.name !== "bytes") {
          throw new Error("Expected bytes");
        }
        return [field.name, {
          type: "array",
          items: { type: "integer", minimum: 0, maximum: 255 },
        }];
      })),
      required: fields.filter((f) => !f.optional).map((f) => f.name),
      additionalProperties: false,
    },
  };
}

/** Runs one call per model response through the harness's host command tools. */
async function job(client: Adapter) {
  const runId = crypto.randomUUID();
  let branch: number[] = [];
  let responseId = "";
  let catalog: RowTool[] = [];

  await using host = startCommandHost({
    list() {
      const { tools } = client.discover();
      expect(tools.some((t) => t.name === "delete")).toBe(false);
      catalog = tools.filter((t) =>
        t.toolClass === "read" || t.name === "branch"
      );
      return Response.json({ commands: catalog.map(command) });
    },
    async run(body, request) {
      if (
        request.headers.get(COMMAND_RUN_ID_HEADER) !== runId ||
        !body || typeof body !== "object" || !("id" in body) ||
        typeof body.id !== "string" || !("args" in body) ||
        !("actor" in body) || body.actor !== client.principal
      ) throw new Error("Missing command or wrong run");
      const { id, args } = body;
      const tool = catalog.find((t) => t.name === id);
      if (!tool && id !== "delete") {
        throw new Error("Unexpected command");
      }
      try {
        const result = tool?.toolClass === "read"
          ? await client.readTool(id, args)
          : await client.callTool(id, args, responseId, 0);
        if (!("label" in result)) throw new Error("Unexpected proposal");
        return Response.json({
          ok: true,
          id,
          data: result.value,
          status: "status" in result ? result.status : "read",
          reads: [{
            ref: "row:" + id,
            revision: null,
            coverage: { kind: "body" },
            ifc: result.label,
          }],
        });
      } catch (error) {
        if (
          id !== "delete" || !(error instanceof Error) ||
          error.message !== "Unknown row verb"
        ) {
          throw error;
        }
        return Response.json({ ok: false, id, code: "refused", reads: [] });
      }
    },
  });
  const calls = [
    { name: "list_commands", input: { detail: ["branch"] } },
    { name: "run_command", input: { command: "members", args: {} } },
    { name: "run_command", input: { command: "branches", args: {} } },
    {
      name: "run_command",
      input: { command: "branch", args: { position: [...new Uint8Array(8)] } },
    },
    { name: "run_command", input: { command: "delete", args: {} } },
    { name: "run_command", input: { command: "branches", args: {} } },
  ];
  const loop = new CfHarnessPromptLoop({
    model: "fixture",
    runId,
    sandboxRuntime: new ScriptedSandbox(),
    gatewayAuthMode: "none",
    cfcEnforcementModeOverride: "enforce-strict",
    allowedToolIds: ["list_commands", "run_command"],
    loomCommands: { url: host.url, actor: client.principal, runId },
    modelClient: {
      providerId: "fixture",
      complete({ transcript, tools }) {
        expect(tools.map((t) => t.toolId).sort()).toEqual([
          "list_commands",
          "run_command",
        ]);
        const results = transcript.filter((m) => m.role === "tool");
        const turn = results.length;
        const last = results.at(-1);
        if (last) {
          expect(last.toolCallId).toBe(responseId);
          const result = JSON.parse(last.content);
          switch (turn) {
            case 1: {
              const names = result.entries.map((e: { name: string }) => e.name);
              expect(names).toEqual(catalog.map((t) => t.name));
              expect(names).toContain("members");
              expect(names).toContain("branches");
              expect(result.entries).toContainEqual(expect.objectContaining({
                name: "branch",
                inputSchema: expect.objectContaining({
                  required: ["position"],
                }),
              }));
              break;
            }
            case 2:
              expect(result.entry.value.data.edits).toContainEqual(
                expect.objectContaining({
                  kind: "update",
                  fields: expect.objectContaining({
                    subject: [...parseDid(client.issuer)!],
                  }),
                }),
              );
              break;
            case 3:
              expect(result.entry.value.data).toEqual({
                edits: [],
                hasMore: false,
              });
              break;
            case 4:
              expect(result.entry.value.status).toBe("committed");
              branch = result.entry.value.data;
              expect(branch).toHaveLength(8);
              break;
            case 5:
              expect(result.outcome).toMatchObject({
                id: "delete",
                ok: false,
                code: "not_granted",
                hostCode: "refused",
              });
              break;
            case 6:
              expect(result.entry.value.data.edits).toContainEqual(
                expect.objectContaining({
                  kind: "update",
                  fields: expect.objectContaining({ branch, base: "0" }),
                }),
              );
              break;
          }
        }
        const call = calls[turn];
        if (!call) {
          return Promise.resolve({
            assistant: {
              role: "assistant",
              content: "Created one branch. Deletion was refused.",
            },
          });
        }

        return Promise.resolve({
          assistant: {
            role: "assistant",
            content: "",
            toolCalls: [{
              id: "row-branch-" + turn,
              type: "function",
              function: {
                name: call.name,
                arguments: JSON.stringify(call.input),
              },
            }],
          },
        });
      },
    },
  });
  const result = await loop.runPrompt({
    prompt:
      "Inspect the membership, fork at batch zero, and check the surviving branches.",
    promptSlotBinding: directPromptSlotBindingFor(runId),
    onTranscriptEvent({ message }) {
      if (message.role !== "assistant" || !message.toolCalls?.length) return;
      expect(message.toolCalls).toHaveLength(1);
      client.beginTurn();
      responseId = message.toolCalls[0].id;
    },
  });
  expect(result.modelTurns).toBe(7);
  expect(result.finalAssistantText).toBe(
    "Created one branch. Deletion was refused.",
  );
  expect(host.requests.map((r) => r.runId)).toEqual(calls.map(() => runId));
  return Uint8Array.from(branch);
}

/** Runs the application tests against a newly created directory space. */
async function withRoot(
  run: (
    url: string,
    server: string,
    key: SigningKey,
    second: SigningKey,
    directory: { space: string; entity: string },
  ) => Promise<void>,
) {
  const key = new SigningKey();
  await withDirectory(key, async (url, server) => {
    const { space } = await create(url, server, key);
    await run(url, server, key, new SigningKey(), { space, entity: "~root" });
  });
}

describe("live-delegation", () => {
  it("installs and revises source under an owner delegation with no read ceiling", async () => {
    const issuer = new SigningKey();
    await withDirectory(issuer, async (url, server) => {
      const directory = await create(url, server, issuer);
      const { agent, policy } = delegate(issuer, new SigningKey(), directory);
      const admin = await connectRowAdapter(
        url,
        { ...agent, readBound: undefined },
        server,
        policy,
      );
      try {
        const entry = "main.tsx";
        const source =
          `import {pattern,type PatternState,UI} from "@commonfabric/pattern-language";
export const Page = pattern((s: PatternState<{}>) => ({[UI]: <p>Hello</p>}));`;
        const bundle = (text: string) => ({
          entry,
          modules: new Map([[entry, new TextEncoder().encode(text)]]),
        });
        const install = await admin.save(
          bundle(source),
          { kind: "first" },
          "install",
          0,
          "init",
        );
        const { result, revision } = install.value;
        if (result.kind !== "accepted" || revision !== 1n) {
          throw new Error("Installation failed: " + result.kind);
        }
        const update = () =>
          admin.save(
            { ...bundle("// edited\n" + source), lock: result.lock },
            { kind: "expectedRevision", revision },
            "install",
            1,
            "check",
          );
        for (const saved of [await update(), await update()]) {
          expect(saved.value.result.kind).toBe("accepted");
          expect(saved.value.revision).toBe(2n);
          expect(saved.value.clientEventId).toBe(
            deriveToolCallEventId("install", 1).toHex(),
          );
        }
      } finally {
        await admin.close();
      }
    });
  });

  it("boots the shipped harness with a signed delegation and reads from the selected space", async () => {
    const issuer = new SigningKey();
    await withDirectory(issuer, async (url, server) => {
      const directory = await create(url, server, issuer);
      const seed = crypto.getRandomValues(new Uint8Array(32));
      const { agent, policy } = delegate(
        issuer,
        new SigningKey(seed),
        directory,
      );
      const verified = verifyAgentSession(agent, policy.ceiling);
      const dir = await Deno.makeTempDir();
      try {
        const seedFile = dir + "/agent";
        await Deno.writeFile(seedFile, seed, { mode: 0o600 });
        await Deno.writeTextFile(
          dir + "/run.json",
          JSON.stringify({
            address: "cf://" + new URL(url).host + "/" + directory.space +
              "/~space",
            server,
            seedFile,
            chain: verified.chain.map((x) => x.toHex()),
            readBound: agent.readBound,
            proposalDirectory: dir,
            operations: [{ kind: "discover" }, {
              kind: "read",
              name: "members",
            }],
          }),
        );
        const run = await new Deno.Command(Deno.execPath(), {
          args: [
            "run",
            "--frozen",
            "-A",
            fromFileUrl(new URL("../main.ts", import.meta.url)),
            "--backend",
            "row",
            dir + "/run.json",
          ],
        }).output();
        if (!run.success) throw new Error(new TextDecoder().decode(run.stderr));
        const [catalog, members] = new TextDecoder().decode(run.stdout).trim()
          .split("\n").map((line) => JSON.parse(line));
        expect(catalog.views).toContain("members");
        expect(members.value.edits.length).toBeGreaterThan(0);
      } finally {
        await Deno.remove(dir, { recursive: true });
      }
    });
  });

  it("isolates signed sessions and checks views and verb outcomes before disclosure", async () => {
    await withRoot(async (url, server, a, b, directory) => {
      let restricted = false;
      const policy: RowObservation = {
        ceiling: [],
        label: (observation) => {
          if (
            observation.kind === "view" && !observation.delivery.rows.length
          ) return undefined;
          return restricted && observation.kind !== "interface"
            ? { confidentiality: ["secret"] }
            : {};
        },
      };
      const alice = await connectRowAdapter(
        url,
        a,
        server,
        policy,
        undefined,
        directory,
      );
      try {
        const bob = await connectRowAdapter(
          url,
          {
            ...delegate(a, b, { space: directory.space, entity: "~space" })
              .agent,
            directory,
          },
          server,
          {
            ceiling: [a.did],
            label: () => ({}),
          },
          undefined,
          directory,
        );
        try {
          expect(alice.principal).toBe(a.did);
          expect(bob.principal).toBe(b.did);
          expect(alice.sessionId).not.toBe(bob.sessionId);
          expect(alice.discover().verbs.map((v) => v.name)).toEqual(["add"]);
          const view = alice.discover().views[0];
          const before = await alice.read(view);
          expect(before.label).toEqual({});
          const args = new FrameWriter("payload");
          args.u32(1);
          args.u32(0);
          args.u8(2);
          args.u64(7n);
          const result = await alice.call("add", args.finish());
          expect(result.value.kind).toBe("committed");
          expect(await alice.read(view)).not.toEqual(before);
          expect(() => alice.startTask("add", "harness", new Uint8Array()))
            .toThrow("non-repeatable");
          restricted = true;
          await expect(alice.read(view)).rejects.toThrow(
            "Opaque row observation",
          );
          await expect(alice.call("add", new Uint8Array())).rejects.toThrow(
            "Opaque row observation",
          );
          expect((await bob.readTool(view)).value.edits.length).toBeGreaterThan(
            0,
          );
          await expect(bob.call("missing", new Uint8Array())).rejects.toThrow(
            "Unknown row verb",
          );
        } finally {
          await bob.close();
        }
      } finally {
        await alice.close();
      }
    });
  });

  it("describes, reads and replays the same model action without plan bytes", async () => {
    await withRoot(async (url, server, key, _b, directory) => {
      const client = await connectRowAdapter(url, { key, directory }, server, {
        ceiling: [],
        label: () => ({}),
      });
      try {
        const { tools, views } = client.discover();
        expect(tools.find((t) => t.name === "add")?.toolClass).toBe("write");
        await expect(client.readTool(views[0], {}, { projection: [999] }))
          .rejects.toThrow("projection");
        const before = await client.readTool(views[0]);
        const add = () => client.callTool("add", { "0": 7 }, "response", 0);
        const reader = client.followTool(views[0]).getReader();
        expect((await reader.read()).value).toMatchObject({ kind: "first" });
        const [first, concurrent] = await Promise.all([add(), add()]);
        expect(first.status).toBe("committed");
        if (first.status !== "committed") throw new Error("Missing commit");
        expect(first.handles).toEqual([first.value]);
        expect(concurrent).toEqual(first);
        expect((await reader.read()).value).toMatchObject({ kind: "frame" });
        await reader.cancel();
        expect((await client.outcome("add", "response", 0)).status).toBe(
          "committed",
        );
        const after = await client.readTool(views[0], {}, { projection: [0] });
        expect(after.positions.space > before.positions.space).toBe(true);
        expect(after.value.edits.some((e) => e.kind === "update")).toBe(true);
        expect(await add()).toEqual(first);
        await expect(client.callTool("add", { "0": 8 }, "response", 0)).rejects
          .toThrow("Conflicting");
        expect(await client.readTool(views[0], {}, { projection: [0] }))
          .toEqual(after);
        client.beginTurn();
        const next = await client.readTool(views[0]);
        expect(next.value.edits[0].handle).not.toEqual(
          after.value.edits[0].handle,
        );
        await expect(client.call("add", new Uint8Array())).rejects.toThrow(
          "callTool",
        );
      } finally {
        await client.close();
      }
    });
  });

  it("redelivers a call after reconnecting under the same principal", async () => {
    await withRoot(async (url, server, key, _b, directory) => {
      const created = Date.now();
      const apply = async () => {
        const client = await connectRowAdapter(
          url,
          { key, directory: { ...directory, rootViewId: 0 } },
          server,
          {
            ceiling: [],
            label: () => ({}),
          },
        );
        try {
          const outcome = await client.callTool(
            "add",
            { "0": 42 },
            "durable",
            1,
            created,
          );
          expect(outcome.status).toBe("committed");
          const read = await client.readTool(client.discover().views[0]);
          return read.positions;
        } finally {
          await client.close();
        }
      };
      const first = await apply();
      expect(await apply()).toEqual(first);
    });
  });

  it("commits a bounded agent call once and refuses reviewed actions and reads beyond its ceiling", async () => {
    const issuer = new SigningKey(), key = new SigningKey();
    await withDirectory(issuer, async (url, identity) => {
      const target = await create(url, identity, issuer);
      const { agent, link, ids, policy } = delegate(issuer, key, target);
      const app = {
        ...agent,
        directory: { space: target.space, entity: "~root" as const },
      };
      const root = await connectRowAdapter(url, app, identity, policy);
      try {
        const { views, verbs } = root.discover();
        expect(views).toHaveLength(1);
        expect(verbs).toEqual([]);
        expect((await root.readTool(views[0])).value.edits).toEqual([]);
      } finally {
        await root.close();
      }
      await expect(
        connectRowAdapter(url, app, identity, policy, "00".repeat(32)),
      )
        .rejects.toThrow("Row directory target unavailable");

      const client = await connectRowAdapter(url, agent, identity, policy);
      let members: number;
      try {
        expect(client.principal).toBe(key.did);
        expect(client.issuer).toBe(issuer.did);
        expect(client.delegationIds).toEqual([link.id.toHex()]);
        const { tools, views } = client.discover();
        expect(views).toContain("members");
        members = tools.find((t) => t.name === "members")!.id;
        expect((await client.readTool("members")).value.edits).not.toEqual([]);
        expect(tools.find((t) => t.name === "branch")?.toolClass).toBe("write");
        expect(tools.some((t) => t.name === "delete")).toBe(false);
        const before = await client.readTool("branches");
        expect(before.value.edits).toEqual([]);
        // Fork the empty application log at batch zero.
        const branch = () =>
          client.callTool(
            "branch",
            { position: [...new Uint8Array(8)] },
            "response",
            3,
          );
        const result = await branch();
        expect(result.status).toBe("committed");
        expect(await branch()).toEqual(result);
        const id = deriveToolCallEventId("response", 3).toHex();
        expect(ids).toEqual([id, id]);
        await expect(client.outcome("branch", "response", 3)).rejects.toThrow(
          "outcome refused",
        );
        const after = await client.readTool("branches");
        expect(after.value.edits.filter((e) => e.kind === "update"))
          .toHaveLength(1);
        expect(after.positions.space).toBe(before.positions.space + 1n);
        const saved = await client.save(
          {
            entry: "main.ts",
            modules: new Map([[
              "main.ts",
              new TextEncoder().encode("export default 1;"),
            ]]),
          },
          { kind: "first" },
          "install",
          0,
          "init",
        );
        expect(saved.value.result.kind).toBe("refused");
        expect(
          (await client.callTool(
            "instantiate",
            {
              lineage: [...new Uint8Array(32).fill(1)],
              bindings: {},
              root: false,
            },
            "create",
            1,
          )).status,
        ).toBe("committed");
        await expect(client.callTool("name", {}, "create", 2)).rejects.toThrow(
          "Unknown row verb",
        );
      } finally {
        await client.close();
      }

      // Exercise admission below the tool filter, which hides reviewed actions.
      const session = await openSession(
        url,
        identity,
        verifyAgentSession(agent, policy.ceiling),
      );
      try {
        const outcome = await session.invoke({
          kind: "event",
          ...session.target,
          handler: spaceVerbs.delete,
          planHash: session.description.planHash,
          clientEventId: deriveToolCallEventId("response", 4).toHex(),
          createdAtMs: Date.now(),
          dependencies: [],
          sessionValues: new Uint8Array(),
          arguments: spaceArguments(
            new Map([[1, { kind: "bytes", value: parseDid(target.space)! }]]),
          ),
        });
        expect(outcome).toMatchObject({
          kind: "rejected",
          reason: { class: "evidence" },
        });
      } finally {
        await session.close();
      }
      const limited = await openSession(
        url,
        identity,
        verifyAgentSession({ ...agent, readBound: [] }, []),
      );
      try {
        expect(limited.description.exports.some((e) => e.name === "members"))
          .toBe(false);
        const read = (view: number) =>
          limited.subscribe(view, new Uint8Array(), {
            once: true,
            window: { count: 10, cursor: new Uint8Array() },
          });
        expect((await read(1)).kind).toBe("first");
        await expect(read(members)).rejects.toThrow("Row subscription refused");
      } finally {
        await limited.close();
      }
    });
  });

  it("completes a delegated harness job and leaves one branch after a refused deletion", async () => {
    const issuer = new SigningKey(), key = new SigningKey();
    await withDirectory(issuer, async (url, identity) => {
      const directory = await create(url, identity, issuer);
      const { agent, ids, policy } = delegate(issuer, key, directory);
      const client = await connectRowAdapter(url, agent, identity, policy);
      let branch: Uint8Array;
      try {
        branch = await job(client);
        expect(ids).toEqual([deriveToolCallEventId("row-branch-3", 0).toHex()]);
      } finally {
        await client.close();
      }
      const reader = await openSession(
        url,
        identity,
        verifyAgentSession({ key: issuer, directory }, [issuer.did]),
      );
      try {
        const view = reader.description.exports.find((e) =>
          e.name === "branches"
        )!;
        const first = await reader.subscribe(view.id, new Uint8Array(), {
          once: true,
          window: { cursor: new Uint8Array(), count: 10 },
        });
        const rows = decodeRows(first, first.subId, reader.description);
        const updates = rows.edits.filter((e) => e.kind === "update");
        expect(updates).toHaveLength(1);
        expect(rows.hasMore).toBe(false);
        expect(updates[0].fields.get(1)?.value).toEqual({
          kind: "bytes",
          value: branch,
        });
        expect(updates[0].fields.get(2)?.value).toEqual({
          kind: "int",
          value: 0n,
        });
      } finally {
        await reader.close();
      }
    });
  });
});
