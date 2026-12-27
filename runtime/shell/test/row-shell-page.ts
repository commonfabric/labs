/** Browser host for the native directory's compiled counter template. */

import {
  DeviceIdentity,
  registerHome,
  type RowSession,
} from "@commonfabric/lib-shell/row";
import {
  bindWasmCore,
  decodeClientMessage,
  decodeServerMessage,
  encodeMessage,
  firstTransport,
  FrameReader,
  RowClientHost,
  WebSocketRowTransport,
} from "@commonfabric/client";
import { parseAddressStrict } from "@commonfabric/client/address";

import { browserCoreCodec } from "../../core/abi/browser-codec.ts";
import {
  bindBootstrapKey,
  querySocketOutcome,
} from "../../client/src/host/transport.ts";
import { receive } from "../../client/conformance/matrix.ts";
import { parseDid, SigningKey } from "../../client/src/identity/mod.ts";
import { bootRowShell, keepTab, readLocation } from "../src/row/mod.ts";
import { connect, open, redeem, resolveRoot } from "./row-shell-wire.ts";

declare global {
  function promptRoot(): Promise<string>;
  function recordLink(verb: string, statement: string): Promise<void>;
}

const identity = document.querySelector("meta[name=server]")!.getAttribute(
  "content",
)!;
const deployment = { url: location.origin, identity };

function spaceOf(address: string) {
  return parseAddressStrict(address).space!;
}

/** Opens a new engine connection using the device persisted by the join. */
async function authenticate(device: DeviceIdentity) {
  const connection = await connect(deployment);
  const reply = await open(connection.socket, identity, device);
  if (reply.kind !== "welcome") throw new Error("Device refused");
  return { ...connection, token: reply.token };
}

/** Wires the shell session to the renderer's binary transport and Wasm core. */
async function runtime() {
  const device = await DeviceIdentity.restore(
    localStorage,
    undefined,
    identity,
  );
  if (!device) throw new Error("Missing linked device");
  const { address } = readLocation(new URL(location.href));
  let session: RowSession;
  let socket: WebSocket;
  let token: Uint8Array;
  let host: RowClientHost;
  const live = new WebSocketRowTransport();
  function unexpected(): never {
    throw new Error("Unexpected session replacement");
  }
  return Promise.resolve({
    tab,
    device,
    deployment: { identity, base: new URL(location.origin) },
    listen(current: RowSession) {
      session = current;
      return () => host.close();
    },
    peer: {
      async connect() {
        ({ socket, token } = await authenticate(device));
      },
      async subscribeFresh() {
        const id = parseDid(spaceOf(address))!.toHex();
        const response = await fetch("/spaces/" + id + "/api/bootstrap", {
          headers: { Authorization: "Bearer " + token.toHex() },
        });
        if (!response.ok) {
          throw new Error("Bootstrap failed " + response.status);
        }
        const metadata = await response.json();
        bindBootstrapKey(socket, metadata);
        const { spaceId: space, instances } = metadata;
        if (
          space !== id ||
          instances.length !== 1
        ) throw new Error("Unexpected root");
        const { instanceId: instance, rootViewId: view } = instances[0];
        const sub = {
          space,
          instance,
          view,
          subId: 1,
          parameters: new Uint8Array(),
          window: { cursor: new Uint8Array(), count: 10 },
          includeChanges: false,
        };
        const request = encodeMessage({
          ...sub,
          kind: "subscribe",
          requestId: 1,
          heldPlanHashes: [],
        });
        socket.send(request);
        const bytes = await receive(socket);
        const first = decodeServerMessage(bytes);
        if (first.kind !== "first" || !await session.receive(space, first)) {
          throw new Error("Missing first frame");
        }
        live.connect(socket);
        const transport = firstTransport(request, bytes, live);
        const wasm = await WebAssembly.instantiateStreaming(
          fetch("/commonfabric_core_wasm.wasm"),
        );
        host = new RowClientHost({
          document,
          root: document.querySelector("main")!,
          sessionId: new FrameReader(first.identifiers, "payload").identifier(),
          core: bindWasmCore(wasm.instance.exports),
          codec: browserCoreCodec,
          transport: {
            ...transport,
            send(bytes) {
              const message = decodeClientMessage(bytes);
              if (message.kind !== "event") return transport.send(bytes);
              session.submit(message, "Add");
              return true;
            },
          },
          entryCounter: {
            count(entry) {
              performance.mark(entry);
            },
          },
          onOutcome: (outcome) => session.settle(outcome),
          onError: console.error,
          onRenderIssues: console.error,
          onSubscriptionRefused: () => console.error("Subscription refused"),
        });
        host.subscribe(sub);
      },
      queryOutcome: (event: Parameters<typeof querySocketOutcome>[1]) =>
        querySocketOutcome(socket, event),
      send: (bytes: Uint8Array<ArrayBuffer>) => live.send(bytes),
      discard: unexpected,
      replace: unexpected,
    },
    display() {
      document.title = address;
    },
  });
}

const tab = keepTab();
const boot = bootRowShell({
  preview() {
    throw new Error("Unexpected preview");
  },
  async join(request) {
    try {
      const root = new SigningKey(
        Uint8Array.fromHex(await globalThis.promptRoot()),
      );
      await registerHome({ base: new URL(location.origin), identity }, root);
      const device = await DeviceIdentity.link(
        localStorage,
        () => Promise.resolve(root),
        identity,
        BigInt(Date.now() + 120000),
        (verb, bytes) => globalThis.recordLink(verb, bytes.toBase64()),
      );
      // The oldest supported WebKit lacks `await using`.
      const connection = await authenticate(device);
      try {
        const target = await redeem(
          connection.socket,
          spaceOf(request.address),
          request,
        );
        // Exercise the new member's access while the directory still owns the space.
        await resolveRoot(connection.socket, target);
      } finally {
        await connection[Symbol.asyncDispose]();
      }
    } catch (error) {
      console.error(error);
      throw error;
    }
  },
}, runtime);
// Sample before yielding to even the first microtask of boot.
document.body.dataset.fragmentCleared = String(location.hash === "");
await boot;
