/** Authenticated CRAB exchanges shared by the browser and the Deno shell tests. */

import { assert } from "@std/assert";

import type { DeviceIdentity } from "@commonfabric/lib-shell/row";
import {
  decodeControl,
  decodeDescription,
  decodeResolution,
  decodeServerMessage,
  encodeControl,
  encodeDescription,
  encodeMessage,
  encodeResolution,
  invitationKey,
  spaceVerbs,
} from "@commonfabric/row-client/protocol";

import { receive } from "../../row-client/conformance/matrix.ts";
import { browserSupport } from "../../row-client/src/boot/manifest.ts";
import { sessionSocket } from "../../row-client/src/host/transport.ts";
import { parseDid } from "../../row-client/src/identity/mod.ts";
import type { InvitationClient } from "../src/row/mod.ts";

/** The native directory and its pinned signing principal. */
export type Deployment = { url: string; identity: string };

/** Keeps each WebSocket alive through its final delivery and close event. */
export async function connect({ url, identity }: Deployment) {
  const socket = await sessionSocket(url, identity);
  socket.binaryType = "arraybuffer";
  const closed = Promise.withResolvers<void>();
  socket.addEventListener("close", () => closed.resolve(), { once: true });
  return {
    socket,
    async [Symbol.asyncDispose]() {
      socket.close();
      await closed.promise;
    },
  };
}

/** Reads a single event receipt from a dedicated socket. */
export async function receipt(socket: WebSocket) {
  const frame = decodeServerMessage(await receive(socket));
  if (frame.kind !== "frame") {
    throw new Error("Expected receipt, got " + frame.kind);
  }
  assert(frame.outcomes.length === 1);
  return frame;
}

/** Authenticates the linked device and verifies the signed welcome. */
export async function open(
  socket: WebSocket,
  identity: string,
  device: DeviceIdentity,
  core: typeof browserSupport | null = browserSupport,
) {
  const challenge = decodeControl(await receive(socket));
  if (challenge.kind !== "challenge") throw new Error("Missing challenge");
  const proof = device.open(
    new URL(socket.url),
    identity,
    challenge,
    core ?? browserSupport,
  );
  assert(proof.message.signingKey !== device.principal);
  assert(proof.message.chain.length === 1);
  // A row client receives projected fields. An engine receives dictionaries.
  socket.send(
    encodeControl(
      core ? proof.message : { ...proof.message, clientKind: "row" },
    ),
  );
  const reply = decodeControl(await receive(socket));
  if (reply.kind === "welcome") proof.accept(reply);
  return reply;
}

/** Instance addressed by a space invitation. */
export type Target = { space: string; instance: string; address: string };

/** Resolves the invited space’s root and describes its public exports. */
export async function resolveRoot(
  socket: WebSocket,
  invitation: Omit<Target, "instance"> & { instance?: string },
) {
  socket.send(
    encodeResolution({
      kind: "resolve",
      requestId: 1,
      address: invitation.address.replace(/~space$/, "~root"),
    }),
  );
  const resolved = decodeResolution(await receive(socket));
  if (
    resolved.kind !== "resolved" || resolved.result.kind !== "found" ||
    resolved.result.target.kind !== "instance"
  ) throw new Error("Root unavailable");
  const { entity: instance, space, target } = resolved.result;
  assert(instance !== invitation.instance);
  assert(space === invitation.space);
  socket.send(
    encodeDescription({ kind: "describe", requestId: 2, space, instance }),
  );
  const description = decodeDescription(await receive(socket));
  if (description.kind !== "described") throw new Error("Missing description");
  assert(description.planHash === target.plan);
  const view = description.exports.find((e) => e.kind === "view");
  const add = description.exports.find((e) =>
    e.kind === "verb" && e.name === "add"
  );
  if (!view || !add) throw new Error("Missing root exports");
  return { space, instance, description, view: view.id, handler: add.id };
}

/** Root subscription and event coordinates. */
export type Root = Awaited<ReturnType<typeof resolveRoot>>;

/** Redeems a writer link, routing by the public instance ID. */
export async function redeem(
  socket: WebSocket,
  space: string,
  request: Parameters<InvitationClient["join"]>[0],
) {
  const clientEventId = crypto.getRandomValues(new Uint8Array(32)).toHex();
  const { invitationId, secret } = request.arguments;
  assert(request.instance);
  const target = {
    space: parseDid(space)!.toHex(),
    instance: request.instance,
    address: request.address,
  };
  socket.send(
    encodeMessage({
      kind: "event",
      space: target.space,
      instance: target.instance,
      handler: spaceVerbs.redeem,
      clientEventId,
      createdAtMs: Date.now(),
      dependencies: [],
      sessionValues: new Uint8Array(),
      arguments: invitationKey(Uint8Array.fromHex(invitationId), secret),
    }),
  );
  const outcome = (await receipt(socket)).outcomes[0];
  assert(
    outcome.kind === "committed" &&
      outcome.clientEventId === clientEventId,
  );
  return target;
}
