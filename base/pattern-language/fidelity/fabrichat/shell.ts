/** Serves the native fixture with the installed member and child bindings. */

import {
  serve,
  withServer,
} from "../../../../runtime/row-client/integration/browser.ts";
import { openSession } from "../../../../runtime/row-client/demo/session.ts";
import {
  prepareShell,
  resolveFirst,
} from "../../../../runtime/row-client/src/boot/assets.ts";
import { firstScreen } from "../../../../runtime/row-client/src/boot/mod.ts";
import {
  decodeServerMessage,
  encodeMessage,
  FrameWriter,
} from "../../../../runtime/row-client/src/protocol/mod.ts";
import { prerenderWindow } from "../../../../runtime/ui/src/v2/test-utils/prerender.ts";

interface Plan {
  hash: string;
  inputs: number[][];
  rootViewId: number;
  localEditors?: [number, number][];
}

/** Binds public fixture occurrences to their verified provider plans. */
export async function withMembers(
  dir: string,
  fixture: string,
  plans: Plan[],
  providers: (Plan & { id: number[] })[],
  visit: (origin: string) => Promise<void>,
) {
  // The demo shell normally writes an empty member table after the child
  // columns. Populate that section from the same IDs as the store projection.
  const bindings = new FrameWriter("payload");
  bindings.list(plans.slice(1), ({ hash, inputs }) => {
    bindings.bytes(Uint8Array.fromHex(hash));
    bindings.list(inputs, (entry) => entry.forEach((n) => bindings.u32(n)));
  });
  bindings.u32(providers.length);
  for (const p of providers) {
    bindings.bytes(new Uint8Array(p.id));
    bindings.bytes(Uint8Array.fromHex(p.hash));
  }
  const columns = bindings.finish();
  const read = (file: string) => Deno.readFile(dir + "/public/" + file);
  const wasm = await read("commonfabric_core_wasm.wasm");
  const module = await WebAssembly.compile(wasm);
  const shell = prepareShell(
    wasm,
    await read("worker.js"),
    await read("main.js"),
    false,
  );
  const LocalSocket = WebSocket as typeof WebSocket & {
    new (
      url: URL,
      options: { headers: HeadersInit; protocols: string[] },
    ): WebSocket;
  };
  await withServer(fixture, [dir + "/server.json"], async (address) => {
    const origin = "http://" + address;
    const headers = { Origin: origin };
    const sockets = new Map<string, WebSocket>();
    try {
      await serve(async (req) => {
        const url = new URL(req.url);
        if (url.hostname !== "127.0.0.1" || req.method !== "GET") {
          return new Response(null, { status: 403 });
        }
        const upstream = sockets.get(url.pathname);
        if (upstream && req.headers.get("origin") === url.origin) {
          if (req.headers.get("upgrade") !== "websocket") {
            return new Response(null, { status: 400 });
          }
          sockets.delete(url.pathname);
          const { socket, response } = Deno.upgradeWebSocket(req, {
            protocol: "cf-row-v1",
          });
          socket.binaryType = "arraybuffer";
          socket.onmessage = (event) => upstream.send(event.data);
          upstream.onmessage = (event) => {
            const frame = decodeServerMessage(new Uint8Array(event.data));
            if (frame.kind === "frame" && frame.identifiers.length) {
              // A refresh replaces the entire client binding table. Retain
              // the server's identifiers and reinstall the fixture bindings.
              const ids = new FrameWriter("payload");
              ids.bytes(frame.identifiers);
              ids.bytes(columns);
              socket.send(
                encodeMessage({ ...frame, identifiers: ids.finish() }),
              );
            } else socket.send(event.data);
          };
          socket.onclose = () => upstream.close();
          upstream.onclose = () => socket.close();
          return response;
        }
        if (
          url.pathname !== "/" ||
          req.headers.get("sec-fetch-mode") !== "navigate" ||
          req.headers.get("sec-fetch-site") !== "none" ||
          !["0", "1"].includes(url.searchParams.get("viewer") ?? "")
        ) return new Response(null, { status: 404 });
        const viewer = Number(url.searchParams.get("viewer"));
        const { socket, frame, sub, viewers } = await openSession(
          origin,
          viewer,
          plans[0],
          (url) => new LocalSocket(url, { headers, protocols: ["cf-row-v1"] }),
          headers,
        );
        const generation = crypto.randomUUID();
        const live = "/live/" + generation;
        sockets.set(live, socket);
        const window = prerenderWindow();
        try {
          const screen = await firstScreen(
            window.document as unknown as Document,
            generation,
            encodeMessage({ ...sub, includeChanges: true }),
            await resolveFirst(frame, module, columns),
          );
          return shell.response(screen, {
            generation,
            live,
            viewer,
            viewers,
            localEditors: plans[0].localEditors,
          });
        } finally {
          await window.happyDOM.close();
        }
      }, visit);
    } finally {
      for (const socket of sockets.values()) socket.close();
    }
  });
}
