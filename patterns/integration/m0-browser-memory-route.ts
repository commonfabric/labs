/** Observe the memory WebSocket handshake in each browser's dedicated worker. */

import { withStuckNet } from "@commonfabric/test-support/stuck-net";

type Target = { type: string; targetId: string };

type CdpEvent = {
  id?: number;
  method?: string;
  sessionId?: string;
  result?: { targetInfos?: Target[]; sessionId?: string };
  error?: { message: string };
  params?: {
    sessionId?: string;
    targetInfo?: Target;
    requestId?: string;
    url?: string;
    response?: { status: number };
  };
};

/**
 * Attach before navigation, so each new worker waits until Network events
 * are enabled. A measurement must see a successful memory upgrade to the
 * expected origin, and a later direct connection invalidates that browser.
 */
export async function observeMemoryRoute(endpoint: string, memory: URL) {
  const socket = new WebSocket(endpoint);
  const opened = Promise.withResolvers<void>();
  const firstUpgrade = Promise.withResolvers<void>();
  const pending = new Map<number, PromiseWithResolvers<CdpEvent["result"]>>();
  const destinations = new Map<string, URL>();
  let nextId = 0;
  let failure: Error | undefined;

  const fail = (error: Error) => {
    failure ??= error;
    opened.reject(error);
    firstUpgrade.resolve();
    for (const reply of pending.values()) reply.reject(error);
    pending.clear();
  };
  socket.addEventListener("open", () => opened.resolve(), { once: true });
  socket.addEventListener("error", () => fail(new Error("CDP socket failed")));
  socket.addEventListener("close", () => fail(new Error("CDP socket closed")));

  const send = (
    method: string,
    params: Record<string, unknown> = {},
    sessionId?: string,
  ) => {
    const id = ++nextId;
    const result = Promise.withResolvers<CdpEvent["result"]>();
    pending.set(id, result);
    socket.send(JSON.stringify({ id, method, params, sessionId }));
    return result.promise;
  };

  socket.addEventListener("message", ({ data }) => {
    const { id, method, params, sessionId, result, error } = JSON.parse(
      String(data),
    ) as CdpEvent;
    if (id !== undefined) {
      const reply = pending.get(id);
      pending.delete(id);
      if (error) reply?.reject(new Error(error.message));
      else reply?.resolve(result);
    } else if (method === "Target.attachedToTarget" && params?.sessionId) {
      const targetSession = params.sessionId;
      void (async () => {
        if (params.targetInfo?.type === "worker") {
          await send("Network.enable", {}, targetSession);
        }
        await send("Runtime.runIfWaitingForDebugger", {}, targetSession);
      })().catch(fail);
    } else if (method === "Network.webSocketCreated" && params?.url) {
      const url = new URL(params.url);
      if (url.pathname === memory.pathname) {
        destinations.set(`${sessionId}:${params.requestId}`, url);
        if (url.origin !== memory.origin) {
          fail(new Error(`Browser memory socket bypassed the proxy: ${url}`));
        }
      }
    } else if (
      method === "Network.webSocketHandshakeResponseReceived" && params
    ) {
      const key = `${sessionId}:${params.requestId}`;
      const destination = destinations.get(key);
      destinations.delete(key);
      if (
        destination?.origin === memory.origin &&
        params.response?.status === 101
      ) firstUpgrade.resolve();
    }
  });

  try {
    await withStuckNet(opened.promise, "CDP socket connection");
    const targets = await withStuckNet(
      send("Target.getTargets"),
      "CDP targets",
    );
    for (const target of targets?.targetInfos ?? []) {
      if (target.type !== "page") continue;
      const attached = await withStuckNet(
        send("Target.attachToTarget", {
          targetId: target.targetId,
          flatten: true,
        }),
        "CDP page attachment",
      );
      if (!attached?.sessionId) throw new Error("No attached CDP page session");
      await withStuckNet(
        send("Target.setAutoAttach", {
          autoAttach: true,
          waitForDebuggerOnStart: true,
          flatten: true,
        }, attached.sessionId),
        "CDP worker subscription",
      );
    }
    return {
      async verify() {
        if (failure) throw failure;
        await withStuckNet(
          firstUpgrade.promise,
          `Browser upgrade on ${memory}`,
        );
        if (failure) throw failure;
      },
      close() {
        socket.close();
      },
    };
  } catch (error) {
    socket.close();
    throw error;
  }
}
