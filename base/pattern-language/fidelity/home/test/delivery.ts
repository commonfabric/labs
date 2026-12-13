/** Compares stock shell and server first paint for the embedded Piece probe. */

import { expect } from "@std/expect";
import { join, resolve } from "@std/path";

import { openLocalSession } from "../../../../../runtime/row-client/demo/session.ts";
import { withServer } from "../../../../../runtime/row-client/integration/browser.ts";
import { resolveFirst } from "../../../../../runtime/row-client/src/boot/assets.ts";
import {
  decodeServerMessage,
  encodeMessage,
  type ServerMessage,
} from "../../../../../runtime/row-client/src/protocol/mod.ts";

const dir = resolve(Deno.args[0]);
const { plans } = JSON.parse(
  await Deno.readTextFile(join(dir, "manifest.json")),
);
expect(plans).toHaveLength(3);
const config = join(dir, "server.json");
const settings = JSON.parse(await Deno.readTextFile(config));
settings.listen = "127.0.0.1:0";
await Deno.writeTextFile(config, JSON.stringify(settings));
const wasm = await WebAssembly.compile(
  await Deno.readFile(join(dir, "public/commonfabric_core_wasm.wasm")),
);
await withServer(
  resolve(Deno.args[1]),
  ["--dev-principals", "2", config],
  async (address) => {
    const { socket, frame, sub } = await openLocalSession(
      "http://" + address,
      0,
      plans[0],
    );
    try {
      const reply = Promise.withResolvers<ServerMessage>();
      socket.onmessage = (e) =>
        reply.resolve(decodeServerMessage(new Uint8Array(e.data)));
      socket.onclose = () => reply.reject(new Error("Probe disconnected"));
      socket.send(
        encodeMessage({ ...sub, subId: 2, requestId: 2, includeChanges: true }),
      );
      const server = await reply.promise;
      console.log("Native first paint", server.kind);
      await resolveFirst(frame, wasm);
      expect(server.kind).toBe("first");
    } finally {
      socket.close();
    }
  },
);
