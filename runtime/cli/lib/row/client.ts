/** A sequential CLI driver over the signed row transport. */

import { isObjectNotArray } from "@commonfabric/js-values/types";
import {
  formatAddress,
  parseAddressStrict,
} from "@commonfabric/row-client/address";
import {
  type Bytes,
  decodeDescription,
  decodeResolution,
  decodeServerMessage,
  type Described,
  encodeDescription,
  encodeMessage,
  encodeResolution,
  type KnownServerMessage,
  type ResolvedMessage,
  type SavePattern,
  type SubscribeMessage,
} from "@commonfabric/row-client/protocol";

import { authenticateSocket } from "../../../row-client/src/host/transport.ts";
import {
  SigningKey,
  verifyPrincipalSignature,
} from "../../../row-client/src/identity/mod.ts";
import { type RowAddress, spaceId } from "./address.ts";

/** Reads the key locally without putting seed material on the command line. */
export async function readKey(file = Deno.env.get("CF_ROW_IDENTITY")) {
  if (!file) {
    throw new Error(
      "Use --identity or CF_ROW_IDENTITY to select a row seed file",
    );
  }
  const bytes = await Deno.readFile(file);
  if (bytes.length === 32) return new SigningKey(bytes);
  const hex = new TextDecoder().decode(bytes).trim();
  if (!/^[a-fA-F0-9]{64}$/.test(hex)) {
    throw new TypeError("Expected a 32-byte row identity seed");
  }
  return new SigningKey(Uint8Array.fromHex(hex));
}

/** Discovers the signed socket without sending credentials or following redirects. */
export async function detectServerKind(origin: string) {
  const legacy = { kind: "legacy" } as const;
  try {
    const base = new URL(origin);
    const response = await fetch(new URL("/.well-known/cf-server", base), {
      credentials: "omit",
      redirect: "error",
      cache: "no-store",
    });
    if (!response.ok) {
      await response.body?.cancel();
      return legacy;
    }
    const document: unknown = await response.json();
    if (!isObjectNotArray(document)) return legacy;
    const { signature, ...body } = document;
    const { identity, socket } = body;
    if (
      typeof identity !== "string" || typeof signature !== "string" ||
      typeof socket !== "string" || !socket || !Array.isArray(body.offers) ||
      !body.offers.every((feature) => typeof feature === "string") ||
      !Array.isArray(body.requires) || !body.requires.every((feature) =>
        typeof feature === "string"
      )
    ) return legacy;
    const url = new URL(socket, base);
    const bytes = new TextEncoder().encode(
      "cf-row/description\0" + base.host + "\0" + JSON.stringify(body),
    );
    if (
      url.origin !== base.origin || url.username || url.password || url.hash ||
      url.search ||
      !verifyPrincipalSignature(identity, bytes, Uint8Array.fromHex(signature))
    ) return legacy;
    return {
      kind: "compiled-row",
      description: { ...body, identity, socket },
    } as const;
  } catch {
    return legacy;
  }
}

/** The three CRAB decoders consume a single delivery sequence. */
type Reply = KnownServerMessage | ResolvedMessage | Described;

function decode(bytes: Bytes) {
  const frame = decodeServerMessage(bytes);
  if (frame.kind !== "unknown") return frame;
  if (frame.tag === 21) {
    const reply = decodeResolution(bytes);
    if (reply.kind === "resolved") return reply;
  }
  if (frame.tag === 23) {
    const reply = decodeDescription(bytes);
    if (reply.kind === "described") return reply;
  }
}

/** Looks up only routing metadata authorized for this session. */
async function roots(origin: string, space: string, token: Bytes) {
  const options = {
    headers: { Authorization: "Bearer " + token.toHex() },
    redirect: "error",
    cache: "no-store",
  } as const;
  let response = await fetch(origin + "/api/bootstrap", options);
  if (response.status === 404) {
    await response.body?.cancel();
    response = await fetch(
      origin + "/spaces/" + space + "/api/bootstrap",
      options,
    );
  }
  if (!response.ok) {
    await response.body?.cancel();
    // Directory deployments expose instances through the signed socket.
    if (response.status === 404) return;
    throw new Error("Space unavailable");
  }
  const body: unknown = await response.json();
  if (
    !isObjectNotArray(body) || body.spaceId !== space ||
    !Array.isArray(body.instances)
  ) {
    throw new Error("Invalid space bootstrap");
  }
  return body.instances.map((item: unknown) => {
    if (
      !isObjectNotArray(item) || typeof item.instanceId !== "string" ||
      typeof item.planHash !== "string" ||
      typeof item.rootViewId !== "number" ||
      !/^[a-f0-9]{64}$/.test(item.instanceId) ||
      !/^[a-f0-9]{64}$/.test(item.planHash) ||
      !Number.isInteger(item.rootViewId)
    ) throw new Error("Invalid root");
    return {
      instance: item.instanceId,
      planHash: item.planHash,
      view: item.rootViewId,
    };
  });
}

/** Opens a plan-free session and optionally pins a previously verified server. */
export async function openCliRowSession(
  origin: string,
  key: SigningKey,
  pin?: string,
) {
  const found = await detectServerKind(origin);
  if (found.kind !== "compiled-row") {
    throw new Error("No signed compiled-row server at " + origin);
  }
  const { identity, socket: path } = found.description;
  if (pin !== undefined && pin !== identity) {
    throw new Error("Different row server");
  }
  const url = new URL(path, origin);
  url.protocol = url.protocol === "https:" ? "wss:" : "ws:";
  const socket = new WebSocket(url, "cf-row-v1");
  const closed = Promise.withResolvers<void>();
  let failure: Error | undefined;
  let receive: ((reply: Reply) => void) | undefined;
  let reject: ((error: Error) => void) | undefined;
  let sequence = 0n;
  let request = 0;

  function stop(error: Error) {
    failure ??= error;
    reject?.(failure);
    socket.close();
  }

  socket.onclose = () => {
    stop(new Error("Row session closed"));
    closed.resolve();
  };
  async function close() {
    socket.close();
    await closed.promise;
  }

  const welcome = await authenticateSocket(socket, {
    key,
    identity,
    onEnd: (message) => {
      failure = new Error("Row session ended (" + message.reason + ")");
    },
  }).catch(async (error) => {
    await close();
    throw error;
  });
  socket.onmessage = ({ data }) => {
    try {
      if (!(data instanceof ArrayBuffer)) {
        throw new Error("Expected binary reply");
      }
      const reply = decode(new Uint8Array(data));
      if (!reply) return;
      if (reply.seq !== ++sequence) throw new Error("Unexpected row sequence");
      receive?.(reply);
    } catch (cause) {
      stop(new Error("Invalid row delivery", { cause }));
    }
  };

  /** Matches only this request. Unsolicited frames advance the sequence. */
  async function exchange<T>(
    bytes: Bytes,
    select: (reply: Reply) => T | undefined,
  ) {
    if (failure) throw failure;
    if (receive) throw new Error("Concurrent row request");
    const pending = Promise.withResolvers<T>();
    reject = pending.reject;
    receive = (reply) => {
      const value = select(reply);
      if (value !== undefined) pending.resolve(value);
    };
    try {
      socket.send(bytes);
      return await pending.promise;
    } finally {
      receive = reject = undefined;
    }
  }

  /** Matches the baseline to both the request and the subscription. */
  async function subscribe(
    space: string,
    instance: string,
    view: number,
    options: Pick<
      SubscribeMessage,
      "projection" | "once" | "parameters" | "window"
    >,
  ) {
    const subId = ++request;
    const reply = await exchange(
      encodeMessage({
        kind: "subscribe",
        requestId: subId,
        subId,
        space,
        instance,
        view,
        includeChanges: false,
        heldPlanHashes: [],
        ...options,
      }),
      (m) =>
        (m.kind === "first" || m.kind === "refusal") &&
          m.requestId === subId && m.subId === subId
          ? m
          : undefined,
    );
    if (reply.kind === "refusal") {
      throw new Error("Row subscription " + reply.reason);
    }
    return reply;
  }

  return {
    origin,
    server: identity,
    principal: welcome.principal,
    close,
    subscribe,
    async resolve(address: RowAddress) {
      const requestId = ++request;
      const result = await exchange(
        encodeResolution({
          kind: "resolve",
          requestId,
          address: formatAddress(address),
        }),
        (m) =>
          m.kind === "resolved" && m.requestId === requestId
            ? m.result
            : undefined,
      );
      if (result.kind === "found") {
        const canonical = parseAddressStrict(result.canonical);
        if (
          result.space !== spaceId(address) ||
          canonical.space !== address.space ||
          canonical.authority.host !== address.authority.host ||
          canonical.authority.port !== address.authority.port ||
          (result.target.kind !== "space" &&
            (canonical.entity?.kind !== "row" ||
              canonical.entity.id.toHex() !== result.entity))
        ) {
          throw new Error("Inconsistent resolution");
        }
      }
      return result;
    },

    /** Establishes empty-window demand for deployments with bootstrap data. */
    async demand(
      space: string,
      select: { instance: string } | { planHash: string },
    ) {
      const instances = await roots(origin, space, welcome.token);
      if (!instances) return;
      const root = instances.find((item) =>
        "instance" in select
          ? item.instance === select.instance
          : item.planHash === select.planHash
      );
      if (!root) {
        if ("instance" in select) throw new Error("Instance unavailable");
        return;
      }
      const first = await subscribe(space, root.instance, root.view, {
        window: { cursor: new Uint8Array(), count: 0 },
        parameters: new Uint8Array(),
        projection: [],
      });
      return {
        ...root,
        release: () =>
          socket.send(
            encodeMessage({ kind: "unsubscribe", subId: first.subId }),
          ),
      };
    },
    async describe(space: string, instance: string) {
      const requestId = ++request;
      const reply = await exchange(
        encodeDescription({ kind: "describe", requestId, space, instance }),
        (m) =>
          (m.kind === "described" || (m.kind === "refusal" && !m.subId)) &&
            m.requestId === requestId
            ? m
            : undefined,
      );
      if (reply.kind === "refusal") {
        throw new Error("Description " + reply.reason);
      }
      return reply;
    },
    invoke(wire: Bytes, id: string) {
      return exchange(
        wire,
        (m) =>
          m.kind === "frame"
            ? m.outcomes.find((o) => o.clientEventId === id)
            : undefined,
      );
    },
    save(input: Omit<SavePattern, "kind" | "requestId">) {
      const requestId = ++request;
      return exchange(
        encodeMessage({ kind: "save", requestId, ...input }),
        (m) =>
          m.kind === "saved" && m.requestId === requestId
            ? m.result
            : undefined,
      );
    },
    async source(space: string, planHash: string) {
      const requestId = ++request;
      const result = await exchange(
        encodeMessage({ kind: "source", space, planHash, requestId }),
        (m) =>
          m.kind === "bundle" && m.requestId === requestId
            ? m.result
            : undefined,
      );
      if (result.planHash !== planHash) {
        throw new Error("Unexpected source plan");
      }
      return result;
    },
  };
}

/** One authenticated command and its ordered request stream. */
export type CliRowSession = Awaited<ReturnType<typeof openCliRowSession>>;
