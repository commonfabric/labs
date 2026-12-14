/** Creates spaces and submits reviewed membership changes on a signed directory. */

import { basename } from "@std/path";

import { sha256 } from "@commonfabric/content-hash";
import {
  type Bytes,
  decodeSpaceMessage,
  encodeMessage,
  encodeSpaceMessage,
  genesisSigningBytes,
  type ResultValue,
  spaceArguments,
  type SpaceRequest,
  spaceReviewEvidence,
  spaceReviewSigningBytes,
  spaceVerbs,
} from "@commonfabric/row-client/protocol";

import type { CliRowSession } from "../../cli/lib/row/client.ts";
import {
  authenticateSocket,
  sessionSocket,
} from "../../row-client/src/host/transport.ts";
import { parseDid, SigningKey } from "../../row-client/src/identity/mod.ts";

const random = () => crypto.getRandomValues(new Uint8Array(32)).toHex();

/** Installation inputs for a single-module rewritten pattern. */
export interface Pattern {
  source: string;
  plan: string;
  lock: string;
}

/** Coordinates of the reserved instance returned by signed creation. */
export interface Created {
  space: string;
  did: string;
  /** Digest of the signed genesis statement persisted by the directory. */
  genesisHash: string;
  instance: string;
}

/** Subjects and permanent role codes of the reserved grant verb. */
export interface Member {
  did: string;
  role: "READ" | "WRITE" | "OWNER";
}

const roles = { READ: 1, WRITE: 2, OWNER: 3 };

/** Opens a dedicated stream for creation and nonce replies. */
export async function directory(session: CliRowSession, key: SigningKey) {
  const identity = session.server;
  const socket = await sessionSocket(session.origin, identity);
  const closed = Promise.withResolvers<void>();
  socket.onclose = () => closed.resolve();
  try {
    await authenticateSocket(socket, { identity, key });
  } catch (error) {
    socket.close();
    await closed.promise;
    throw error;
  }
  let requestId = 0;
  let sequence = 0n;
  const nonces = new Set<string>();

  async function exchange(message: SpaceRequest) {
    if (socket.readyState !== WebSocket.OPEN) {
      throw new Error("Directory connection closed");
    }
    const response = Promise.withResolvers<ArrayBuffer>();
    socket.onmessage = (event) => response.resolve(event.data);
    const end = () => response.reject(new Error("Directory connection ended"));
    socket.addEventListener("close", end);
    try {
      socket.send(encodeSpaceMessage(message));
      const reply = decodeSpaceMessage(new Uint8Array(await response.promise));
      if (
        !("seq" in reply) || reply.seq !== ++sequence ||
        reply.requestId !== message.requestId
      ) throw new Error("Unexpected directory response");
      return reply;
    } finally {
      socket.onmessage = null;
      socket.removeEventListener("close", end);
    }
  }

  async function invoke(
    created: Created,
    handler: number,
    args: Bytes,
    evidence?: Bytes,
  ) {
    const clientEventId = random();
    const wire = encodeMessage({
      kind: "event",
      space: created.space,
      instance: created.instance,
      handler,
      arguments: args,
      clientEventId,
      createdAtMs: Date.now(),
      sessionValues: new Uint8Array(),
      dependencies: [],
      evidence,
    });
    const result = await session.invoke(wire, clientEventId);
    if (result.kind !== "committed") {
      throw new Error(
        "Reserved verb " + handler + " failed with " + result.kind,
      );
    }
    return result.result;
  }

  async function instantiate(
    created: Created,
    { lineage, plan, planHash }: {
      lineage: string;
      plan: string;
      planHash: string;
    },
  ) {
    const args = spaceArguments(
      new Map<number, ResultValue>([
        [1, { kind: "bytes", value: Uint8Array.fromHex(lineage) }],
        [2, { kind: "record", fields: new Map() }],
        [3, { kind: "bool", value: false }],
      ]),
    );
    const result = await invoke(created, spaceVerbs.instantiate, args);
    if (
      result.kind !== "value" || result.value.kind !== "bytes" ||
      result.value.value.length !== 32
    ) throw new Error("Missing instance receipt");
    return {
      instance: result.value.value.toHex(),
      plan,
      lineage,
      planHash,
    };
  }

  return {
    async close() {
      socket.close();
      await closed.promise;
    },
    async create(): Promise<Created> {
      const signer = new SigningKey();
      const genesis = {
        space: parseDid(signer.did)!.toHex(),
        firstOwner: parseDid(key.did)!.toHex(),
        createdAtMs: BigInt(Date.now()),
      };
      const statement = genesisSigningBytes(genesis);
      const reply = await exchange({
        kind: "create",
        requestId: ++requestId,
        genesis: {
          ...genesis,
          signature: signer.sign(statement).toHex(),
        },
      });
      if (
        reply.kind !== "created" || reply.result.kind !== "created" ||
        reply.result.space !== genesis.space
      ) throw new Error("Directory refused signed creation");
      return {
        space: genesis.space,
        instance: reply.result.spaceInstance,
        did: signer.did,
        genesisHash: sha256(statement).toHex(),
      };
    },
    async install(created: Created, pattern: Pattern) {
      const entry = basename(pattern.source);
      const planHash = sha256(Deno.readFileSync(pattern.plan)).toHex();
      const saved = await session.save({
        space: created.space,
        clientEventId: random(),
        bundle: {
          entry,
          modules: new Map([[entry, Deno.readFileSync(pattern.source)]]),
          lock: Deno.readFileSync(pattern.lock),
        },
        lockMode: "check",
        condition: { kind: "first" },
        expectedPlanHash: planHash,
      });
      if (
        saved.kind !== "accepted" || saved.outcome.kind !== "committed" ||
        saved.planHash !== planHash
      ) {
        throw new Error(
          "Save failed " +
            JSON.stringify(
              saved.kind === "accepted" ? saved.outcome.kind : saved,
            ),
        );
      }
      const { lineage } = JSON.parse(new TextDecoder().decode(saved.lock));
      return await instantiate(created, {
        lineage,
        planHash,
        plan: pattern.plan,
      });
    },
    instantiate,
    async membership(created: Created, member: Member, revoke = false) {
      const verbId = revoke ? spaceVerbs.revoke : spaceVerbs.grant;
      const subject = member.did === "*"
        ? new Uint8Array()
        : parseDid(member.did);
      if (!subject) throw new Error("Invalid member");
      const fields = new Map<number, ResultValue>([[1, {
        kind: "bytes",
        value: subject,
      }]]);
      if (!revoke) fields.set(2, { kind: "enum", value: roles[member.role] });
      const args = spaceArguments(fields);
      const reply = await exchange({
        kind: "review",
        requestId: ++requestId,
        space: created.space,
        verbId,
      });
      if (reply.kind !== "nonce" || nonces.has(reply.nonce)) {
        throw new Error("Missing fresh review nonce");
      }
      nonces.add(reply.nonce);
      const signed = spaceReviewSigningBytes({
        space: created.space,
        verbId,
        arguments: args,
        nonce: reply.nonce,
        gestureTimeMs: BigInt(Date.now()),
        surface: "terminal",
      });
      await invoke(
        created,
        verbId,
        args,
        spaceReviewEvidence(signed, key.sign(signed)),
      );
      return { ...member, nonce: reply.nonce, surface: "terminal" as const };
    },
    async leave(created: Created) {
      await invoke(created, spaceVerbs.leave, spaceArguments(new Map()));
    },
  };
}
