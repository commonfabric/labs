/** Sends sequential transition requests across spaces on one signed session. */

import {
  type Bytes,
  decodeClientMessage,
  encodeDescription,
  encodeMessage,
  encodeResolution,
  type SavePattern,
  type ViewWindow,
} from "@commonfabric/row-client/protocol";

import {
  Connection,
  type Delivery,
} from "../../row-client/src/driver/connection.ts";
import { RowUnavailable } from "../../row-client/src/driver/mod.ts";
import {
  checkedSpaceKey,
  sessionSocket,
} from "../../row-client/src/host/transport.ts";
import {
  didFromDigest,
  type SigningKey,
} from "../../row-client/src/identity/mod.ts";
import {
  signInvocation,
  signSave,
} from "../../row-client/src/trusted/interaction.ts";

/** Opens a pinned session and retains only the current request's reply. */
export async function openSession(
  origin: string,
  key: SigningKey,
  server: string,
) {
  const connection = new Connection(
    await sessionSocket(origin, server),
    server,
  );
  let sequence = 0n;
  let request = 0;
  let failure: Error | undefined;
  let pending: {
    receive(reply: Delivery): void;
    reject(error: Error): void;
  } | undefined;

  const welcome = await connection.open(key).catch(async (error) => {
    await connection.close();
    throw error;
  });
  connection.bind(welcome.session ?? 0, (reply) => {
    if (reply.seq !== ++sequence) throw new Error("Unexpected row sequence");
    pending?.receive(reply);
  }, (error) => {
    failure = error;
    pending?.reject(error);
  });

  /** Correlates replies while allowing unrelated frames to advance the sequence. */
  async function exchange<T>(
    wire: Bytes,
    select: (reply: Delivery) => T | undefined,
  ) {
    if (failure) throw failure;
    if (pending) throw new Error("Concurrent transition requests");
    const result = Promise.withResolvers<T>();
    pending = {
      receive(reply) {
        try {
          if (reply.kind === "interaction-failure") {
            throw new RowUnavailable(reply.reason);
          }
          const value = select(reply);
          if (value !== undefined) result.resolve(value);
        } catch (error) {
          result.reject(error);
        }
      },
      reject: result.reject,
    };
    try {
      connection.send(wire, welcome);
      return await result.promise;
    } finally {
      pending = undefined;
    }
  }

  const binding = connection.interaction(welcome.session ?? 0);
  if (!binding) {
    await connection.close();
    throw new Error("Missing signed transition session");
  }
  const spaces = new Map<string, { key: Bytes; planHash: string }>();
  let eventSeq = 0n;

  /** Both reserved actions and installs use the verified directory coordinates. */
  async function coordinates(space: string) {
    const known = spaces.get(space);
    if (known) return known;
    const requestId = ++request;
    const did = didFromDigest(Uint8Array.fromHex(space));
    const reply = await exchange(
      encodeResolution({
        kind: "resolve",
        coordinates: true,
        requestId,
        address: "cf://" + connection.authority + "/" + did + "/~space",
      }),
      (m) => m.kind === "resolved" && m.requestId === requestId ? m : undefined,
    );
    if (!reply.spaceKey || !reply.reservedPlan) {
      throw new RowUnavailable("Missing signing coordinates");
    }
    const result = {
      key: checkedSpaceKey(space, reply.spaceKey),
      planHash: reply.reservedPlan,
    };
    spaces.set(space, result);
    return result;
  }

  return {
    origin,
    server,
    principal: welcome.principal,
    close: () => connection.close(),
    async invoke(wire: Bytes, id: string, reviewed = false) {
      const event = decodeClientMessage(wire);
      if (event.kind !== "event" || event.clientEventId !== id) {
        throw new Error("Invalid transition event");
      }
      const space = await coordinates(event.space);
      return exchange(
        signInvocation(
          { ...event, planHash: event.planHash ?? space.planHash },
          space.key,
          binding,
          key,
          ++eventSeq,
          ++request,
          reviewed ? "terminal" : false,
        ),
        (m) =>
          m.kind === "frame"
            ? m.outcomes.find((outcome) => outcome.clientEventId === id)
            : undefined,
      );
    },
    async save(input: Omit<SavePattern, "kind" | "requestId">) {
      const requestId = ++request;
      const space = await coordinates(input.space);
      return exchange(
        signSave(
          { ...input, kind: "save", requestId },
          space.key,
          binding,
          key,
          ++eventSeq,
        ),
        (m) => {
          if (
            m.kind === "refusal" && m.requestId === requestId
          ) throw new Error("Save refused");
          if (m.kind !== "saved" || m.requestId !== requestId) return;
          if (
            m.clientEventId !== undefined &&
            m.clientEventId !== input.clientEventId
          ) {
            throw new Error("Unexpected save receipt");
          }
          return m.result;
        },
      );
    },
    describe(space: string, instance: string) {
      const requestId = ++request;
      return exchange(
        encodeDescription({ kind: "describe", requestId, space, instance }),
        (m) => {
          if (m.kind === "refusal" && m.requestId === requestId) {
            throw new Error("Description refused");
          }
          if (m.kind === "described" && m.requestId === requestId) return m;
        },
      );
    },
    read(space: string, instance: string, view: number, window: ViewWindow) {
      const subId = ++request;
      return exchange(
        encodeMessage({
          kind: "subscribe",
          requestId: subId,
          subId,
          space,
          instance,
          view,
          window,
          once: true,
          parameters: new Uint8Array(),
          includeChanges: false,
          heldPlanHashes: [],
        }),
        (m) => {
          if (
            (m.kind !== "first" && m.kind !== "refusal") ||
            m.requestId !== subId || m.subId !== subId
          ) return;
          if (m.kind === "refusal") {
            if (m.reason === "busy") throw new Error("Row subscription busy");
            throw new RowUnavailable("Row subscription refused");
          }
          return m;
        },
      );
    },
  };
}

/** One principal's connection for the duration of the transition or verification. */
export type Session = Awaited<ReturnType<typeof openSession>>;
