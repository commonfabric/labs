/** A device-authenticated directory socket with out-of-band update handling. */

import {
  decodeControl,
  decodeRows,
  encodeControl,
  encodeSpaceMessage,
  type EndSession,
  type ResultValue,
  spaceArguments,
  type SpaceRequest,
  spaceVerbs,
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
 * Establishes the local revocation authority and its advertised Home root.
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
      await exchangeGenesis(socket, driver, {
        kind: "create",
        requestId: 2,
        genesis: signGenesis(key, key.did, homeRoot),
      });
    }
    // Another tab can win creation between resolution and genesis.
    const instance = await driver.spaceInstance();
    if (!homeRoot) return;
    const address = `cf://${base.host}/${key.did}/~root`;
    const root = await driver.resolve(address);
    if (root.kind === "found") return;
    if (root.kind === "unavailable") throw new Error("Home unavailable");
    // A personal space can have a custom lineage or no declared root.
    const metadata = await driver.read(2, { instance });
    const declared = metadata.edits.find((e) => e.kind === "update")?.fields
      .get(2)?.value;
    if (declared?.kind !== "bytes" || declared.value.toHex() !== homeRoot) {
      return;
    }
    await installHome(driver, instance, homeRoot, identity);
    const installed = await driver.resolve(address);
    if (
      installed.kind !== "found" || installed.target.kind !== "instance" ||
      installed.space !== space || installed.target.lineage !== homeRoot
    ) {
      throw new Error("Home installation failed");
    }
  } finally {
    if (driver) await driver.close();
    else socket.close();
  }
}

/** A review follow stages the deployment's release without enabling automatic upgrades. */
async function stagedHome(
  driver: RowDriver,
  instance: string,
  follow: string,
) {
  const description = await driver.describe(instance);
  const sub = 1;
  let index = driver.messages.length;
  const first = await driver.subscribe(sub, undefined, { instance, view: 17 });
  if (first.kind !== "first") throw new Error("Home follows unavailable");
  try {
    while (true) {
      const message = await driver.receive(index++);
      if (
        message.kind !== "first" &&
        (message.kind !== "frame" ||
          !message.deltas.some((d) => d.subId === sub))
      ) continue;
      const rows = decodeRows(message, sub, description);
      if (rows.hasMore) throw new Error("Incomplete Home follows");
      if (
        message.kind === "first" &&
        !rows.edits.some((e) => e.kind === "update" && e.id === follow)
      ) {
        throw new Error("Missing Home follow");
      }
      for (const edit of rows.edits) {
        if (edit.kind !== "update" || edit.id !== follow) continue;
        // A staging delta carries only changed columns. The follow ID
        // binds it to the publisher and lineage in the original event.
        const active = edit.fields.get(3)?.value;
        if (active?.kind === "bool" && !active.value) {
          throw new Error("Home follow withdrawn");
        }
        const state = edit.fields.get(17)?.value;
        if (state?.kind !== "text" || state.value === "unavailable") continue;
        const number = edit.fields.get(22)?.value;
        if (state.value !== "staged" || number?.kind !== "bytes") {
          throw new Error("Home release unavailable");
        }
        return number;
      }
    }
  } finally {
    driver.unsubscribe(sub);
  }
}

async function installHome(
  driver: RowDriver,
  instance: string,
  lineage: string,
  identity: string,
) {
  const bytes = (hex: string): ResultValue => ({
    kind: "bytes",
    value: Uint8Array.fromHex(hex),
  });
  const call = async (handler: number, ...args: [number, ResultValue][]) => {
    const result = await driver.call(handler, spaceArguments(new Map(args)), {
      instance,
    });
    if (result.kind !== "committed") {
      throw new Error(
        "Home setup refused " + handler + " " + result.kind +
          ("reason" in result ? " " + result.reason.class : ""),
      );
    }
    return result.result;
  };
  const installed = async () => {
    const rows = await driver.read(8, { instance });
    if (rows.hasMore) throw new Error("Incomplete Home catalog");
    for (const row of rows.edits) {
      if (row.kind !== "update") continue;
      const id = row.fields.get(1)?.value, hash = row.fields.get(2)?.value;
      if (
        id?.kind === "bytes" && id.value.toHex() === lineage &&
        hash?.kind === "bytes"
      ) return hash.value.toHex();
    }
  };
  let plan = await installed();
  if (!plan) {
    const publisher = spaceDigest(identity);
    const follow = await call(
      25,
      [1, bytes(lineage)],
      [2, bytes(publisher)],
      [3, bytes(publisher)],
      [4, { kind: "enum", value: 1 }],
      [5, bytes("00".repeat(8))],
      [6, { kind: "bool", value: true }],
    );
    if (follow.kind !== "value" || follow.value.kind !== "bytes") {
      throw new Error("Missing Home follow");
    }
    const number = await stagedHome(
      driver,
      instance,
      follow.value.value.toHex(),
    );
    await call(27, [1, bytes(lineage)], [2, number]);
    plan = await installed();
  }
  if (!plan) throw new Error("Missing Home installation");
  const { result } = await driver.source(plan);
  if (result.kind !== "found" || !result.lock || result.planHash !== plan) {
    throw new Error("Home source unavailable");
  }
  const lock = JSON.parse(new TextDecoder().decode(result.lock));
  const owner = lock.exports.active["input:entry#Home.owner"];
  if (lock.lineage !== lineage || !Number.isInteger(owner)) {
    throw new Error("Missing Home owner input");
  }
  // An explicit empty seed materializes the authenticated owner binding.
  const fields = new Map<number, ResultValue>([[owner, {
    kind: "text",
    value: driver.principal,
  }]]);
  await call(
    spaceVerbs.instantiate,
    [1, bytes(lineage)],
    [2, { kind: "record", fields }],
    [3, { kind: "bool", value: true }],
    [4, { kind: "bytes", value: new TextEncoder().encode("[]") }],
  );
}
