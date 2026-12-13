/** Keeps the initial core requests in order during asynchronous module setup. */

import type { WorkerRequest } from "../src/worker/messages.ts";

const pending: MessageEvent<WorkerRequest>[] = [];
const enqueue = (event: MessageEvent<WorkerRequest>) => pending.push(event);
self.addEventListener("message", enqueue);
// The worker's hash module awaits Wasm before installing the message handler.
// deno-lint-ignore cf-imports/no-inline-module-import -- Capture requests before the worker module starts evaluating.
await import("../src/worker/core-worker.ts");
self.removeEventListener("message", enqueue);
if (!self.onmessage) throw new Error("Missing core worker message handler.");
for (const event of pending) self.onmessage(event);
pending.length = 0;
