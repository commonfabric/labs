/** Development authentication shared by the shell and native fixtures. */

import { sha256 } from "@commonfabric/content-hash";

import { parseDid, SigningKey } from "../src/identity/mod.ts";
import {
  decodeServerMessage,
  encodeMessage,
  FrameReader,
  type SubscribeMessage,
} from "../src/protocol/mod.ts";

import {
  authenticateSocket,
  bindBootstrapKey,
  directoryEndpoint,
  type SessionOptions,
  socketWelcome,
} from "../src/host/transport.ts";
import { SessionSockets } from "../src/host/session-sockets.ts";
import { browserSupport } from "../src/boot/manifest.ts";

/** Private development credentials live in the shell process. */
export interface SessionSigners {
  identity: string;
  keys: SigningKey[];
}

/** Direct browser fixtures receive one private key from the test harness. */
export function browserFixture(viewer: number) {
  const raw = sessionStorage.getItem("row-fixture");
  if (!raw) throw new Error("Missing private row fixture");
  const { space, identity, seed } = JSON.parse(raw);
  const keys: SigningKey[] = [];
  keys[viewer] = new SigningKey(Uint8Array.fromHex(seed));
  return {
    origin: location.origin + "/spaces/" + space,
    signers: { identity, keys },
  };
}

/** Opens the scoped root lookup only after the server verifies the socket. */
export async function connectDirectory(
  origin: string,
  viewer: number,
  signers: SessionSigners,
  understands?: SessionOptions["understands"],
) {
  const { identity, keys } = signers;
  if (!keys[viewer]) throw new Error("Unknown viewer");
  const base = new URL(origin);
  const endpoint = await directoryEndpoint(base, identity);
  const socket = new SessionSockets().open(endpoint.socket);
  try {
    const welcome = await authenticateSocket(socket, {
      identity,
      authority: base.host,
      key: keys[viewer],
      core: browserSupport,
      understands,
    });
    const response = await fetch(origin + "/api/bootstrap", {
      headers: { authorization: "Bearer " + welcome.token.toHex() },
      cache: "no-store",
      redirect: "error",
    });
    if (!response.ok) throw new Error("Root lookup failed " + response.status);
    const metadata = await response.json();
    bindBootstrapKey(socket, metadata);
    return {
      socket,
      token: welcome.token.toHex(),
      metadata: { ...metadata, viewers: keys.map((key) => key.did) },
    };
  } catch (error) {
    socket.close();
    throw error;
  }
}

/** Opens a challenge-bound session and verifies the principal and executable. */
export async function openSession(
  origin: string,
  viewer: number,
  target: { hash: string; rootViewId?: number } | {
    index: number;
    root?: { hash: string; rootViewId?: number };
  },
  signers: SessionSigners,
  understands?: SessionOptions["understands"],
) {
  const { socket, metadata, token } = await connectDirectory(
    origin,
    viewer,
    signers,
    understands,
  );
  const viewers = metadata.viewers;
  try {
    const instance = "hash" in target
      ? metadata.instances.find((item: { planHash: string }) =>
        item.planHash === target.hash
      )
      : metadata.instances[target.index];
    if (!instance || !Number.isInteger(viewer) || !parseDid(viewers[viewer])) {
      throw new Error("Unknown instance or development signer");
    }
    const root = "hash" in target ? target : target.root;
    const offers = socketWelcome(socket)?.offers;
    const sub: SubscribeMessage = {
      kind: "subscribe",
      requestId: 1,
      subId: 1,
      space: metadata.spaceId,
      instance: instance.instanceId,
      view: root?.hash === instance.planHash
        ? root?.rootViewId ?? instance.rootViewId
        : instance.rootViewId,
      parameters: new Uint8Array(),
      window: { cursor: new Uint8Array(), count: 65536 },
      heldPlanHashes: [],
      includeChanges: offers?.includes("first-drawing") ?? false,
    };
    const next = () =>
      new Promise<MessageEvent>((resolve, reject) => {
        socket.onmessage = resolve;
        socket.onerror = reject;
        socket.onclose = () => reject(new Error("Subscription closed"));
      });
    const request = encodeMessage(sub);
    socket.send(request);
    const frame = new Uint8Array((await next()).data);
    socket.onmessage = null;
    socket.onerror = null;
    socket.onclose = null;
    const first = decodeServerMessage(frame);
    if (first.kind !== "first") throw new Error("Subscription refused");
    const ids = new FrameReader(first.identifiers, "payload");
    const sessionId = ids.identifier();
    if (ids.text() !== viewers[viewer]) {
      throw new Error("Unexpected authenticated principal");
    }
    const plans = new FrameReader(first.plans, "payload");
    const count = plans.u32();
    for (let i = 0; i < count; i++) {
      const key = plans.bytes(32).toHex();
      const bytes = plans.blob();
      if (key === instance.planHash && sha256(bytes).toHex() === key) {
        return {
          token,
          planHash: key,
          frame,
          request,
          sub,
          sessionId,
          socket,
          viewers,
        };
      }
    }
    throw new Error("Missing installed executable");
  } catch (error) {
    socket.close();
    throw error;
  }
}

/** A native test may own the keys for the duration of its callback. */
export const localSessions = new Map<
  string,
  { origin: string; signers: SessionSigners }
>();

export function openLocalSession(
  origin: string,
  viewer: number,
  target: Parameters<typeof openSession>[2],
  signers?: SessionSigners,
) {
  const session = signers ? { origin, signers } : localSessions.get(origin);
  if (!session) throw new Error("No active signed development session");
  return openSession(session.origin, viewer, target, session.signers);
}
