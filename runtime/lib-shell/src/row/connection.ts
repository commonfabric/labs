/** A device-authenticated directory socket with out-of-band update handling. */

import {
  decodeControl,
  encodeControl,
  encodeSpaceMessage,
  type EndSession,
  type SpaceRequest,
} from "@commonfabric/row-client/protocol";

import { directorySocket } from "../../../row-client/src/host/transport.ts";
import type { SigningKey } from "../../../row-client/src/identity/mod.ts";
import {
  type DeviceIdentity,
  RowDriver,
  signGenesis,
  spaceDigest,
} from "./device-identity.ts";
import { type Deployment, sessionSocket } from "./reload.ts";

/** Starts control handling before the first challenge and keeps it through renewal. */
export async function connectDevice(
  deployment: Deployment,
  device: DeviceIdentity,
  did: string,
  end: (message: EndSession) => Promise<void>,
) {
  const { identity, base } = deployment;
  const socket = await sessionSocket(base.href, identity);
  socket.binaryType = "arraybuffer";
  const ready = Promise.withResolvers<void>();
  let proof: ReturnType<DeviceIdentity["open"]> | undefined;
  let active = false;
  let ending = false;
  let renewal: ReturnType<typeof setTimeout> | undefined;
  let started = 0;
  let serverTime = 0n;
  let expires = 0n;
  socket.addEventListener("close", () => {
    clearTimeout(renewal);
    if (!ending) ready.reject(new Error("Connection closed"));
  }, { once: true });
  socket.addEventListener("message", (event) => {
    try {
      const bytes = new Uint8Array(event.data);
      if (active && (bytes[5] < 13 || bytes[5] > 19)) return;
      event.stopImmediatePropagation();
      const message = decodeControl(bytes);
      if (message.kind === "closing" || message.kind === "refused") {
        ending = true;
        socket.close();
        end(message).then(
          () =>
            ready.reject(new Error("Session ended (" + message.reason + ")")),
          ready.reject,
        );
        return;
      }
      if (message.kind === "challenge" && !proof) {
        serverTime = message.time;
        started = performance.now();
        // The directory driver decodes projected rows, including panel baselines.
        proof = device.open(base, identity, message);
        socket.send(encodeControl(proof.message));
        return;
      }
      if (message.kind === "welcome" && proof && !active) {
        proof.accept(message, socket);
        active = true;
      } else if (!active || message.kind !== "renewed") {
        throw new Error("Unexpected session message");
      }
      const remaining = Number(message.expires - serverTime) -
        (performance.now() - started);
      if (remaining <= 0) throw new Error("Session expired");
      // A renewal capped by the delegation cannot extend the session.
      // Let the server deliver the terminal message at that deadline.
      if (message.kind === "renewed" && message.expires === expires) return;
      expires = message.expires;
      clearTimeout(renewal);
      renewal = setTimeout(() => {
        if (socket.readyState === WebSocket.OPEN) {
          socket.send(encodeControl(device.renew(message.renewalNonce)));
        }
      }, remaining / 2);
      ready.resolve();
    } catch (error) {
      socket.close();
      ready.reject(error);
    }
  });
  await ready.promise;
  const driver = device.driver(socket, did);
  // Genesis has its own request IDs on the driver's sequence.
  let requestId = 0xffff_ffff;
  const exchange = (request: Extract<SpaceRequest, { kind: "create" }>) =>
    exchangeGenesis(socket, driver, request);
  return { socket, driver, exchange, nextRequest: () => requestId-- };
}

/** A connection owns one driver's subscription and request sequence. */
export type DeviceConnection = Awaited<ReturnType<typeof connectDevice>>;

/** Matches the creation result on a socket that can also carry view updates. */
async function exchangeGenesis(
  socket: WebSocket,
  driver: RowDriver,
  request: Extract<SpaceRequest, { kind: "create" }>,
) {
  let index = driver.messages.length;
  socket.send(encodeSpaceMessage(request));
  while (true) {
    const reply = await driver.receive(index++);
    if (!("requestId" in reply) || reply.requestId !== request.requestId) {
      continue;
    }
    if (reply.kind === "created") return reply;
    if (reply.kind === "refusal") throw new Error("Space operation refused");
  }
}

/**
 * Establishes the local revocation authority before issuing a device link.
 * Only this short-lived session signs as the principal.
 */
export async function registerHome(
  { base, identity }: Deployment,
  key: SigningKey,
) {
  const space = spaceDigest(key.did);
  const { socket, homeRoot } = await directorySocket(base.href, identity);
  let driver: RowDriver | undefined;
  try {
    driver = await RowDriver.authenticate(socket, space, key, identity);
    const result = await driver.resolve(`cf://${base.host}/${key.did}/~space`);
    if (result.kind === "notFound") {
      const reply = await exchangeGenesis(socket, driver, {
        kind: "create",
        requestId: 2,
        genesis: signGenesis(key, key.did, homeRoot),
      });
      if (reply.result.kind === "created" && reply.result.space === space) {
        return;
      }
      // Another tab can win creation between resolution and genesis.
    }
    await driver.spaceInstance();
  } finally {
    if (driver) await driver.close();
    else socket.close();
  }
}
