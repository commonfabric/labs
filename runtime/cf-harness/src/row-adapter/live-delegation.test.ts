/** Exercises the harness against a native directory with a local issuer journal. */

import { expect } from "@std/expect";
import { fromFileUrl } from "@std/path";

import {
  decodeSpaceMessage,
  encodeSpaceMessage,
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
import { verifyAgentSession } from "./delegation.ts";
import {
  connectRowAdapter,
  deriveToolCallEventId,
  type RowObservation,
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

describe("live-delegation", () => {
  it("commits a bounded agent call once and refuses reviewed actions and reads beyond its ceiling", async () => {
    const issuer = new SigningKey(), key = new SigningKey();
    await withDirectory(issuer, async (url, identity) => {
      const target = await create(url, identity, issuer);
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
        const after = await client.readTool("branches");
        expect(after.value.edits.filter((e) => e.kind === "update"))
          .toHaveLength(1);
        expect(after.positions.space).toBe(before.positions.space + 1n);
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
});
