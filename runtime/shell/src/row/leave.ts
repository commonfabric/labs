/** Leaves a space through two dedicated authenticated CRAB sessions. */

import { runLeaveProtocol } from "@commonfabric/pattern-language/home-steps";
import {
  type Bytes,
  decodeDescription,
  decodeResolution,
  decodeRows,
  decodeServerMessage,
  encodeDescription,
  encodeMessage,
  encodeResolution,
  FrameWriter,
  spaceArguments,
  spaceVerbs,
} from "@commonfabric/row-client/protocol";

import { didFromDigest } from "../../../row-client/src/identity/mod.ts";

/** One instance on a dedicated, authenticated binary socket. */
export interface LeaveEndpoint {
  /** Socket reserved for this operation, with no outstanding subscriptions. */
  readonly socket: WebSocket;

  /** Authenticated principal from the verified welcome. */
  readonly principal: string;

  /** Space ID in hexadecimal. */
  readonly space: string;

  /** Instance ID in hexadecimal. */
  readonly instance: string;
}

// Permanent declarations from the personal space pattern's checked root.lock.
const lineage =
  "96775e180fb5dec76c3871216d272bc025d7cd4247fefdb8a92c7fe7ed8af4ac";
const spacesRelation = 2661104318;
const spacesView = 1780424312;
const spacesField = 674433683;
const removeHandler = 740435622;
const meView = 1;

/** Sends one request and releases its listeners even on disconnect. */
async function exchange(socket: WebSocket, bytes: Bytes) {
  const reply = Promise.withResolvers<Bytes>();
  const stop = new AbortController();
  try {
    if (socket.readyState !== WebSocket.OPEN) throw new Error("Session closed");
    socket.addEventListener("message", ({ data }) => {
      if (data instanceof ArrayBuffer) reply.resolve(new Uint8Array(data));
      else reply.reject(new Error("Expected binary reply"));
    }, { signal: stop.signal });
    socket.addEventListener(
      "close",
      () => reply.reject(new Error("Session closed")),
      { signal: stop.signal },
    );
    socket.send(bytes);
    return await reply.promise;
  } finally {
    stop.abort();
  }
}

/** Resolves the public identifiers on the current installation. */
async function describe({ socket, space, instance }: LeaveEndpoint) {
  const reply = decodeDescription(
    await exchange(
      socket,
      encodeDescription({
        kind: "describe",
        requestId: 2,
        space,
        instance,
      }),
    ),
  );
  if (reply.kind !== "described" || reply.requestId !== 2) {
    throw new Error("Missing instance description");
  }
  return reply;
}

/** Reads a complete singleton and checks the current installation. */
async function singleton(
  endpoint: LeaveEndpoint,
  view: typeof spacesView | typeof meView,
) {
  const { socket, space, instance } = endpoint;
  const personal = view === spacesView;
  const first = decodeServerMessage(
    await exchange(
      socket,
      encodeMessage({
        kind: "subscribe",
        requestId: 1,
        subId: 1,
        space,
        instance,
        view,
        projection: personal ? [spacesField] : undefined,
        parameters: new Uint8Array(),
        window: { count: 2, cursor: new Uint8Array() },
        includeChanges: false,
        heldPlanHashes: [],
      }),
    ),
  );
  if (first.kind !== "first" || first.requestId !== 1 || first.subId !== 1) {
    throw new Error("Missing membership baseline");
  }
  // The configured server describes an instance while its view is released.
  const description = await describe(endpoint).finally(() => {
    if (socket.readyState === WebSocket.OPEN) {
      socket.send(encodeMessage({ kind: "unsubscribe", subId: 1 }));
    }
  });
  if (personal && description.lineage !== lineage) {
    throw new Error("Unexpected membership lineage");
  }
  const name = personal ? "spaces" : "me";
  if (
    !description.exports.some((e) =>
      e.kind !== "verb" && e.id === view && e.name === name
    )
  ) {
    throw new Error("Unexpected membership view");
  }
  const rows = decodeRows(first, 1, description);
  const placed = rows.edits.filter((e) => e.kind === "place");
  const updates = rows.edits.filter((e) => e.kind === "update");
  if (
    rows.instance !== instance || rows.view !== view || rows.hasMore ||
    placed.length !== 1 || updates.length !== 1 ||
    placed[0].id !== updates[0].id
  ) throw new Error("Incomplete membership baseline");
  return { fields: updates[0].fields, planHash: description.planHash };
}

/**
 * Checks access to the reserved instance independently of the supplied ID.
 * SPACE-11 hides the entire space once the last grant is gone. A stale
 * instance ID alone can also cause an event rejection while access remains.
 */
async function canOpenTarget({ socket, space, instance }: LeaveEndpoint) {
  const did = didFromDigest(Uint8Array.fromHex(space));
  const reply = decodeResolution(
    await exchange(
      socket,
      encodeResolution({
        kind: "resolve",
        requestId: 3,
        address: `cf://${new URL(socket.url).host}/${did}/~space`,
      }),
    ),
  );
  if (reply.kind !== "resolved" || reply.requestId !== 3) {
    throw new Error("Missing target resolution");
  }
  const { result } = reply;
  if (result.kind === "notFound") return false;
  if (
    result.kind !== "found" || result.target.kind !== "instance" ||
    result.space !== space || result.entity !== instance
  ) throw new Error("Target instance unconfirmed");
  return true;
}

/** Correlates the response with the exact step for this membership. */
async function sendStep(
  { socket, space, instance }: LeaveEndpoint,
  id: Uint8Array,
  handler: number,
  args: Bytes,
  planHash?: string,
) {
  const clientEventId = id.toHex();
  const reply = decodeServerMessage(
    await exchange(
      socket,
      encodeMessage({
        kind: "event",
        clientEventId,
        space,
        instance,
        handler,
        planHash,
        arguments: args,
        createdAtMs: Date.now(),
        dependencies: [],
        sessionValues: new Uint8Array(),
      }),
    ),
  );
  if (
    reply.kind !== "frame" || reply.outcomes.length !== 1 ||
    reply.outcomes[0].clientEventId !== clientEventId
  ) throw new Error("Leave step unconfirmed");
  return reply.outcomes[0];
}

/**
 * Removes the caller's own entry in the target space instance, then the
 * matching occurrence in the owner's Home instance. Retry with fresh sessions
 * for the same principal after an interruption. Use full-authority sessions
 * on the verified deployments. Loss of all access on the target settles the
 * requested absence even when the original receipt is no longer visible.
 */
export async function leaveRowSpace(
  target: LeaveEndpoint,
  home: LeaveEndpoint,
) {
  if (
    !target.principal || target.principal !== home.principal ||
    target.space === home.space
  ) {
    throw new Error("Expected two spaces for the same principal");
  }
  const spaceId = Uint8Array.fromHex(target.space);
  const { fields, planHash } = await singleton(home, spacesView);
  await runLeaveProtocol({
    async membershipRow(spaceId) {
      const entries = fields.get(spacesField)?.value;
      if (fields.size !== 1 || entries?.kind !== "array") {
        throw new Error("Missing spaces listing");
      }
      let match: Uint8Array | undefined;
      for (const entry of entries.items) {
        const row = entry?.kind === "record" ? entry.fields.get(0) : undefined;
        const space = entry?.kind === "record"
          ? entry.fields.get(1)
          : undefined;
        if (
          row?.kind !== "ref" || space?.kind !== "text" ||
          !/^[0-9a-f]{64}$/.test(space.value)
        ) {
          throw new Error("Incomplete membership");
        }
        if (space.value !== spaceId) continue;
        if (match) throw new Error("Ambiguous membership");
        match = Uint8Array.fromHex(row.value);
      }
      if (!match && await canOpenTarget(target)) {
        const { fields: me } = await singleton(target, meView);
        const own = me.get(2)?.value;
        if (own?.kind !== "bool" || own.value) {
          throw new Error("Target absence unconfirmed");
        }
      }
      return match;
    },
    async leave(_space, id) {
      const accessible = await canOpenTarget(target);
      const outcome = await sendStep(
        target,
        id,
        spaceVerbs.leave,
        spaceArguments(new Map()),
      );
      if (outcome.kind === "committed") return;
      // CALL-21 withholds the receipt after self-removal on a private target.
      if (
        !accessible && outcome.kind === "rejected" &&
        outcome.reason.class === "not-found"
      ) return;
      throw new Error("Leave step unconfirmed");
    },
    async removeSpace(id, { membershipRowId, spaceId }) {
      // CRAB event fields in compiler order: membership row reference, space ID.
      const writer = new FrameWriter("payload");
      writer.u32(2);
      writer.u32(0);
      writer.u8(10);
      writer.u32(spacesRelation);
      writer.bytes(Uint8Array.fromHex(membershipRowId));
      writer.u32(1);
      writer.u8(4);
      writer.text(spaceId);
      const outcome = await sendStep(
        home,
        id,
        removeHandler,
        writer.finish(),
        planHash,
      );
      if (outcome.kind !== "committed") {
        throw new Error("Leave step unconfirmed");
      }
    },
  }, spaceId);
}
