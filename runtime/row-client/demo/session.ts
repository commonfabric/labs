/** Development authentication shared by the shell and native fixtures. */

import { sha256 } from "@commonfabric/content-hash";

import { parseDid, type SigningKey } from "../src/identity/mod.ts";
import {
  decodeServerMessage,
  encodeMessage,
  FrameReader,
  type SubscribeMessage,
} from "../src/protocol/mod.ts";

// Deno supplies origin headers through its extended socket constructor.
const LocalSocket = WebSocket as typeof WebSocket & {
  new (
    url: URL,
    options: { headers: HeadersInit; protocols: string[] },
  ): WebSocket;
};

/** Provisioned viewers whose identities are known before server startup. */
export interface SessionSigners {
  /** Signer DIDs in viewer order. */
  viewers: string[];

  /** Signs the native server's challenge for the selected viewer. */
  proof(viewer: number, challenge: string): string;
}

/** Binds the first WebSocket text frame to the pinned server and nonce. */
export function challengeProof(
  key: SigningKey,
  server: string,
  challenge: string,
) {
  const message = JSON.parse(challenge);
  const digest = parseDid(server);
  if (
    !digest || message.server !== server || typeof message.nonce !== "string" ||
    !/^[0-9a-f]{64}$/.test(message.nonce)
  ) {
    throw new Error("Unexpected server challenge");
  }
  const payload = new Uint8Array([
    ...new TextEncoder().encode("commonfabric-row-session/v1\0"),
    ...digest,
    ...Uint8Array.fromHex(message.nonce),
  ]);
  return "cf-auth." + message.nonce + "." + key.did + "." +
    key.sign(payload).toHex();
}

/** Opens a challenge-bound session and verifies the principal and executable. */
export async function openSession(
  origin: string,
  viewer: number,
  target: { hash: string; rootViewId?: number } | {
    index: number;
    root?: { hash: string; rootViewId?: number };
  },
  connect: (url: URL) => WebSocket,
  headers: Record<string, string> = {},
  signers?: SessionSigners,
) {
  const authority = new URL(origin).origin;
  const metadata = await (await fetch(origin + "/api/bootstrap")).json();
  const viewers = signers?.viewers ?? metadata.viewers;
  const instance = "hash" in target
    ? metadata.instances.find((item: { planHash: string }) =>
      item.planHash === target.hash
    )
    : metadata.instances[target.index];
  if (!instance || !Number.isInteger(viewer) || !parseDid(viewers[viewer])) {
    throw new Error("Unknown instance or development signer");
  }
  const root = "hash" in target ? target : target.root;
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
    includeChanges: false,
  };
  const socket = connect(new URL(origin.replace(/^http/, "ws") + "/ws"));
  socket.binaryType = "arraybuffer";
  const next = () =>
    new Promise<MessageEvent>((resolve, reject) => {
      socket.onmessage = resolve;
      socket.onerror = reject;
      socket.onclose = () => reject(new Error("Subscription closed"));
    });
  try {
    const challenge = await next();
    if (!parseDid(JSON.parse(challenge.data).server)) {
      throw new Error("Invalid server DID");
    }
    if (signers) {
      socket.send(signers.proof(viewer, challenge.data));
    } else {
      const auth = await fetch(authority + "/auth/dev/" + viewer, {
        method: "POST",
        headers: { ...headers, "content-type": "application/json" },
        body: challenge.data,
      });
      if (!auth.ok) throw new Error("Development authentication failed");
      socket.send((await auth.json()).proof);
    }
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

/** Opens a loopback session with the origin required by development signers. */
export function openLocalSession(
  origin: string,
  viewer: number,
  target: { hash: string; rootViewId?: number },
  signers?: SessionSigners,
) {
  const headers = { Origin: new URL(origin).origin };
  return openSession(
    origin,
    viewer,
    target,
    (url) => new LocalSocket(url, { headers, protocols: ["cf-row-v1"] }),
    headers,
    signers,
  );
}
