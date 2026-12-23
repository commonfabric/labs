/**
 * A disposable runner for the Rust harness integration test. The test gateway
 * drives the starter. The main agent opens an isolated read-only page.
 */
import { isObjectNotArray } from "@commonfabric/js-values/types";

import { Channel } from "../src/channel.ts";
import { FakeBrowserHost } from "./browsing/fake-browser-host.ts";

const browser = new FakeBrowserHost();
const replies = new Map<
  string,
  PromiseWithResolvers<Record<string, unknown>>
>();

const channel = new Channel((frame) => {
  handle(frame).catch(() => Deno.exit(1));
});

async function request(method: string, params: unknown) {
  const id = crypto.randomUUID();
  const reply = Promise.withResolvers<Record<string, unknown>>();
  replies.set(id, reply);
  channel.receive({ id, method, params });
  return await reply.promise;
}

function object(value: unknown) {
  if (!isObjectNotArray(value)) throw new Error("Expected an object");
  return value;
}

async function handle(frame: unknown) {
  const { id, method, params, result } = object(frame);
  if (typeof id !== "string") throw new Error("Missing ID");
  if (method === undefined) {
    const reply = replies.get(id);
    replies.delete(id);
    reply?.resolve(object(result));
    return;
  }
  if (method === "receipt") {
    channel.receive({ id, result: true });
    return;
  }
  const p = object(params);
  if (method === "browser") {
    const operation = object(p.operation);
    if (
      operation.action !== "session-open" || typeof p.session !== "string" ||
      typeof operation.url !== "string" || operation.kind !== "read-only"
    ) throw new Error("Unexpected browser request");
    const opened = await browser.perform({
      session: p.session,
      operation: {
        action: "session-open",
        kind: "read-only",
        url: operation.url,
      },
    });
    channel.receive({ id, result: opened });
    return;
  }
  if (method !== "run" || p.role !== "main") throw new Error("Unexpected role");
  const child = endpoint(p.tools, async (body) => {
    const { outcome } = await request("tool", {
      run: p.run,
      tool: body.tool,
      input: body.input,
      labelAssumed: false,
    });
    return outcome;
  }, p.task);
  const data = await new Response(Deno.stdin.readable).text();
  await child.shutdown();
  channel.receive({
    id,
    result: { labelAssumed: false, status: "completed", answer: data },
  });
}

function endpoint(
  tools: unknown,
  dispatch: (body: Record<string, unknown>) => Promise<unknown>,
  task?: unknown,
) {
  const secret = crypto.randomUUID();
  return Deno.serve({
    hostname: "127.0.0.1",
    port: 0,
    onListen: ({ port }) => console.log(JSON.stringify({ port, secret, task })),
  }, async (req) => {
    if (req.headers.get("Authorization") !== "Bearer " + secret) {
      return new Response(null, { status: 403 });
    }
    const route = req.method + " " + new URL(req.url).pathname;
    if (route === "GET /tools") return Response.json({ tools });
    if (route === "GET /health") return Response.json({ reachable: true });
    if (route !== "POST /calls") return new Response(null, { status: 404 });
    return Response.json(await dispatch(object(await req.json())));
  });
}

if (import.meta.main) {
  // A missing callback must not leave the test waiting for another binding.
  setTimeout(() => Deno.exit(1), 30000);
  const { tools } = await request("open", {
    taskRole: "direct-command",
    task: "Open the bakery",
    job: "j",
    person: "baker",
    authorizedBy: "intent-1",
    browsingScope: "bread",
    browserHost: { sessions: true },
    givenMore: false,
  });
  const server = endpoint(tools, async (body) => {
    if (body.tool !== "start_browsing") {
      throw new Error("Unexpected starter call");
    }
    const { outcome } = await request("start", {
      call: object(body.context).call,
      input: body.input,
      labelAssumed: false,
      observedOutput: false,
      label: { confidentiality: [] },
    });
    return outcome;
  });
  await server.finished;
}
