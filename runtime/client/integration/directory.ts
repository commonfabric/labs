/** Signed provisioning shared by disposable clients. */

import { RowDriver } from "../src/driver/mod.ts";
import {
  authenticateSocket,
  sessionSocket,
  signSocketInvocation,
} from "../src/host/transport.ts";
import { parseDid, SigningKey } from "../src/identity/mod.ts";
import {
  coseSign1,
  coseToBeSigned,
  decodeServerMessage,
  decodeSpaceMessage,
  encodeSpaceMessage,
  type FirstMessage,
  genesisSigningBytes,
  type ResultValue,
  spaceArguments,
  spaceVerbs,
} from "../src/protocol/mod.ts";
import { templateEvidence } from "../src/trusted/interaction.ts";

/** Binds an invalid gesture proof to a real delivery so it reaches admission. */
export function invalidReview(
  root: { instanceId: string; rootViewId: number },
  first: FirstMessage,
) {
  return templateEvidence(
    { seq: first.seq, bindings: [] },
    { subId: first.subId, view: root.rootViewId },
    first.positions,
    JSON.stringify({
      gesture_time: Date.now(),
      user_inputs: {},
      template_hash: "00".repeat(32),
      action_node: "0",
      instance: root.instanceId,
      owning_row: root.instanceId,
    }),
  );
}

/** Registers a fresh genesis and grants the optional second writer by review. */
export async function createSpace(
  url: string,
  identity: string,
  key: SigningKey,
  root?: string,
  writer?: string,
  signer = new SigningKey(),
) {
  const space = parseDid(signer.did)!.toHex();
  const genesis = {
    space,
    root,
    firstOwner: parseDid(key.did)!.toHex(),
    createdAtMs: BigInt(Date.now()),
  };
  const socket = await sessionSocket(url, identity);
  const closed = Promise.withResolvers<void>();
  socket.onclose = () => closed.resolve();
  try {
    await authenticateSocket(socket, {
      identity,
      key,
      spaceKeys: [signer.publicKey],
    });
    socket.send(
      encodeSpaceMessage({
        kind: "create",
        requestId: 1,
        genesis: {
          ...genesis,
          spaceKey: signer.publicKey.toHex(),
          signature: coseSign1(
            signer.sign(coseToBeSigned(genesisSigningBytes(genesis))),
          ).toHex(),
        },
      }),
    );
    const reply = decodeSpaceMessage(await receive(socket));
    if (
      reply.kind !== "created" || reply.result.kind !== "created" ||
      reply.result.space !== space
    ) throw new Error("Creation refused");
    const instance = reply.result.spaceInstance;
    if (writer) {
      const verbId = spaceVerbs.grant;
      const args = spaceArguments(
        new Map<number, ResultValue>([[1, {
          kind: "bytes",
          value: parseDid(writer)!,
        }], [2, { kind: "enum", value: 2 }]]),
      );
      socket.send(
        await signSocketInvocation(socket, {
          kind: "event",
          space,
          instance,
          handler: verbId,
          clientEventId: crypto.getRandomValues(new Uint8Array(32)).toHex(),
          createdAtMs: Date.now(),
          arguments: args,
          sessionValues: new Uint8Array(),
          dependencies: [],
        }, "terminal"),
      );
      const reply = decodeServerMessage(await receive(socket));
      if (reply.kind !== "frame" || reply.outcomes[0]?.kind !== "committed") {
        throw new Error("Writer grant failed");
      }
    }
    return { space, instance };
  } finally {
    if (socket.readyState !== WebSocket.CLOSED) {
      socket.close();
      await closed.promise;
    }
  }
}

/** Instantiates the signed genesis lineage once through the permanent space instance. */
export async function instantiate(
  driver: RowDriver,
  lineage: string,
  root = true,
  inputs: [number, string][] = [],
) {
  const fields = new Map<number, ResultValue>();
  for (const [id, kind] of inputs) {
    if (kind === "text") fields.set(id, { kind, value: "" });
    else if (kind === "principal") {
      fields.set(id, { kind: "text", value: driver.principal });
    } else if (kind === "int") fields.set(id, { kind, value: 0n });
    else if (kind === "bool") fields.set(id, { kind, value: false });
    else if (kind === "number") fields.set(id, { kind, value: 0 });
  }
  const args = spaceArguments(
    new Map<number, ResultValue>([
      [1, { kind: "bytes", value: Uint8Array.fromHex(lineage) }],
      [2, { kind: "record", fields }],
      [3, { kind: "bool", value: root }],
    ]),
  );
  const created = await driver.call(spaceVerbs.instantiate, args, {
    instance: await driver.spaceInstance(),
  });
  if (
    created.kind !== "committed" || created.result.kind !== "value" ||
    created.result.value.kind !== "bytes"
  ) {
    throw new Error(
      "Instantiation failed " +
        JSON.stringify(
          created,
          (_, v) => typeof v === "bigint" ? String(v) : v,
        ),
    );
  }
  return created.result.value.value.toHex();
}

/** Waits for one binary response or an explicit disconnect. */
export function receive(socket: WebSocket) {
  const next = Promise.withResolvers<Uint8Array<ArrayBuffer>>();
  const stop = new AbortController();
  socket.addEventListener("message", ({ data }) => {
    if (data instanceof ArrayBuffer) next.resolve(new Uint8Array(data));
    else next.reject(new Error("Expected binary row message"));
  }, { signal: stop.signal });
  socket.addEventListener(
    "close",
    () => next.reject(new Error("Closed before response")),
    { signal: stop.signal },
  );
  return next.promise.finally(() => stop.abort());
}
