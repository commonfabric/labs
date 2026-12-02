/**
 * `cf serve`, a prototype server for Treadle (`protocol.md` beside this
 * file): one pattern, run in the CLI's runtime on emulated storage, its UI
 * mounted for each client that asks over a WebSocket.
 *
 * Run: deno run -A runtime/cli/lib/treadle/server.ts <pattern.tsx> [port]
 */

import { WorkerReconciler } from "@commonfabric/html/worker";
import { type Cell, UI } from "@commonfabric/runner";
import { stripSigilCfcLabelViews } from "@commonfabric/runner/cfc";
import { rendererVDOMSchema } from "@commonfabric/runner/schemas";
import { createRuntime, process } from "../dev.ts";

/** A message a client sends (`protocol.md`, "Messages"). */
type ClientMessage =
  | { type: "mount" }
  | { type: "applied"; batchId: number }
  | { type: "event"; handlerId: number; event: { type: string } }
  | { type: "unmount" };

/**
 * Compiles the pattern at `main`, runs one instance of it, and returns the
 * cell holding its UI, read as the renderer reads it.
 */
export async function startPattern(main: string): Promise<Cell<unknown>> {
  const runtime = await createRuntime();
  const { main: exports } = await process(
    { main, run: true, check: true },
    runtime,
  );
  const space = runtime.storageManager.as.did();
  const tx = runtime.edit();
  const result = runtime.getCell<Record<string, unknown>>(
    space,
    `treadle ${main}`,
    undefined,
    tx,
  );
  // deno-lint-ignore no-explicit-any
  runtime.run(tx, exports?.default as any, {}, result);
  await tx.commit().settled;
  await runtime.idle();
  return result.key(UI).asSchema(rendererVDOMSchema);
}

/**
 * Serves `view` on `socket`: each `mount` gets a reconciler of its own, whose
 * batches go out as they are made, and whose handlers the client's events
 * reach as a browser's worker hands them on.
 */
export function attach(socket: WebSocket, view: Cell<unknown>): void {
  let reconciler: WorkerReconciler | undefined;
  let batchId = 0;
  const send = (message: object) => {
    if (socket.readyState === WebSocket.OPEN) {
      socket.send(JSON.stringify(message));
    }
  };
  const unmount = () => {
    const mounted = reconciler;
    reconciler = undefined;
    mounted?.unmount();
  };
  socket.onmessage = (frame) => {
    // A client that breaks the protocol loses its own socket, not the
    // server every other client shares.
    let message: ClientMessage;
    try {
      message = JSON.parse(frame.data);
    } catch {
      return socket.close(1007, "not a JSON text message");
    }
    switch (message.type) {
      case "mount":
        if (reconciler) return socket.close(1008, "a tree is mounted");
        send({ type: "mount", root: 0 });
        reconciler = new WorkerReconciler({
          onOps: (ops) => {
            const id = batchId++;
            send({ type: "batch", batchId: id, ops });
            return id;
          },
          onError: (error) => console.error("treadle:", error.message),
        });
        reconciler.mount(view);
        break;
      case "applied":
        reconciler?.acknowledgeBatchApplied(message.batchId);
        break;
      case "event":
        reconciler?.dispatchEvent(
          message.handlerId,
          stripSigilCfcLabelViews(message.event),
        );
        break;
      case "unmount":
        unmount();
        break;
    }
  };
  socket.onclose = unmount;
}

/** Serves `view` on `127.0.0.1:port`; port 0 picks a free one. */
export function serve(
  view: Cell<unknown>,
  port: number,
): Deno.HttpServer<Deno.NetAddr> {
  return Deno.serve(
    { hostname: "127.0.0.1", port, onListen: () => {} },
    (request) => {
      const { socket, response } = Deno.upgradeWebSocket(request);
      attach(socket, view);
      return response;
    },
  );
}

if (import.meta.main) {
  const [main, port = "7417"] = Deno.args;
  const server = serve(await startPattern(main), Number(port));
  console.error(`cf serve: ws://127.0.0.1:${server.addr.port}/ ${main}`);
}
