/** Runs an instance's compiled interface in a dedicated browser core. */

import {
  type Deployment,
  type DeviceIdentity,
  type RowSession,
  sessionSocket,
} from "@commonfabric/lib-shell/row";
import {
  browserSupport,
  componentBindings,
  decodeClientMessage,
  decodeControl,
  decodeServerMessage,
  encodeControl,
  encodeMessage,
  type EndSession,
  fileSession,
  firstTransport,
  FrameReader,
  openWorkerCore,
  type Reason,
  RowClientHost,
  type ViewSubscription,
  WebSocketRowTransport,
} from "@commonfabric/row-client";

import { browserCoreCodec } from "../../../core/abi/browser-codec.ts";
import { registerComponents } from "../../../row-client/src/boot/components.ts";

/** Same-origin resources pinned by the document that loaded the main module. */
export interface PatternAssets {
  /** Module worker path. */
  worker: string;

  /** Browser core path. */
  wasm: string;
}

/** Opens the engine channel with the same device proof as the directory. */
async function engine(
  server: Deployment,
  device: DeviceIdentity,
  end: (message: EndSession) => Promise<void>,
) {
  const socket = await sessionSocket(server.base.href, server.identity);
  socket.binaryType = "arraybuffer";
  const ready = Promise.withResolvers<string>();
  let proof: ReturnType<DeviceIdentity["open"]> | undefined;
  let active = false;
  let started = 0;
  let serverTime = 0n;
  let expires = 0n;
  let timer: ReturnType<typeof setTimeout> | undefined;
  socket.addEventListener("close", () => {
    clearTimeout(timer);
    ready.reject(new Error("Engine connection closed"));
  }, { once: true });
  socket.addEventListener("message", (event) => {
    try {
      const bytes = new Uint8Array(event.data);
      if (active && (bytes[5] < 13 || bytes[5] > 19)) return;
      event.stopImmediatePropagation();
      const control = decodeControl(bytes);
      if (control.kind === "refused" || control.kind === "closing") {
        void end(control);
        socket.close();
        return;
      }
      if (control.kind === "challenge" && !proof) {
        started = performance.now();
        serverTime = control.time;
        proof = device.open(
          server.base,
          server.identity,
          control,
          browserSupport,
        );
        socket.send(encodeControl(proof.message));
        return;
      }
      if (control.kind === "welcome" && proof && !active) {
        proof.accept(control);
        active = true;
      } else if (control.kind !== "renewed" || !active) {
        throw new Error("Unexpected engine control message");
      }
      const remaining = Number(control.expires - serverTime) -
        (performance.now() - started);
      if (remaining <= 0) throw new Error("Engine session expired");
      if (control.kind === "renewed" && control.expires === expires) return;
      expires = control.expires;
      clearTimeout(timer);
      timer = setTimeout(() => {
        if (socket.readyState === WebSocket.OPEN) {
          socket.send(encodeControl(device.renew(control.renewalNonce)));
        }
      }, remaining / 2);
      if (control.kind === "welcome") ready.resolve(control.token.toHex());
    } catch (error) {
      ready.reject(error);
      socket.close();
    }
  });
  return { socket, token: await ready.promise };
}

/** Waits for the session identifier before creating the worker and renderer. */
async function baseline(socket: WebSocket, sub: ViewSubscription) {
  const request = encodeMessage({
    ...sub,
    kind: "subscribe",
    requestId: 1,
    heldPlanHashes: [],
  });
  const reply = Promise.withResolvers<Uint8Array<ArrayBuffer>>();
  const closed = () => reply.reject(new Error("Engine connection closed"));
  socket.addEventListener("close", closed, { once: true });
  socket.addEventListener(
    "message",
    (event) => reply.resolve(new Uint8Array(event.data)),
    { once: true },
  );
  socket.send(request);
  const bytes = await reply.promise;
  socket.removeEventListener("close", closed);
  const first = decodeServerMessage(bytes);
  if (
    first.kind !== "first" || first.requestId !== 1 || first.subId !== sub.subId
  ) {
    throw new Error("Pattern subscription refused");
  }
  return { first, bytes, request };
}

/** Keeps pattern gestures in the tab journal through reconnect and replacement. */
export async function mountPattern(
  root: HTMLElement,
  sub: ViewSubscription,
  assets: PatternAssets,
  server: Deployment,
  device: DeviceIdentity,
  session: RowSession,
  end: (message: EndSession) => Promise<void>,
  report: (error: unknown) => void,
  onSpaceAct?: (
    input: Readonly<Record<string, unknown>>,
    planHash: string,
  ) => Promise<void>,
) {
  const { socket, token } = await engine(server, device, end);
  const live = new WebSocketRowTransport();
  try {
    const { first, bytes, request } = await baseline(socket, sub);
    const identifiers = new FrameReader(first.identifiers, "payload");
    const sessionId = identifiers.identifier();
    if (
      identifiers.text() !== device.principal ||
      identifiers.identifier() !== sub.space ||
      identifiers.identifier() !== sub.instance
    ) {
      throw new Error("Unexpected pattern subscription target");
    }
    if (!root.isConnected || !await session.receive(sub.space, first)) {
      socket.close();
      return;
    }
    registerComponents();
    live.connect(socket);
    const transport = firstTransport(request, bytes, live);
    const worker = openWorkerCore(
      new URL(assets.wasm, location.origin),
      new URL(assets.worker, location.origin),
    );
    const alert = document.createElement("p");
    alert.setAttribute("role", "alert");
    const refused = (reason: Reason) => {
      alert.textContent = reason.class === "handler" && reason.detail
        ? reason.detail
        : reason.class === "policy"
        ? "This action is not allowed by the space’s policy."
        : "The action could not be completed (" + reason.class + ").";
      root.prepend(alert);
    };
    const host = new RowClientHost({
      document,
      root,
      sessionId,
      core: worker.core,
      releaseCore: worker.close,
      codec: browserCoreCodec,
      confirmReview: (review) =>
        device.reviewPattern(() => Promise.resolve(review)),
      renderer: {
        onSpaceAct,
        components: componentBindings,
        files: sub.instance && sub.branch === undefined
          ? fileSession(server.base, token, sub.space, sub.instance)
          : undefined,
        // Reconciled events carry only a rollback marker in the render
        // stream. Their caller-visible reason arrives in the receipt.
        onRefused: ({ event, reason }) => {
          if (event === undefined) refused(reason);
        },
      },
      entryCounter: {
        count(entry) {
          performance.clearMarks("row-" + entry);
          performance.mark("row-" + entry);
        },
      },
      transport: {
        ...transport,
        send(bytes) {
          const message = decodeClientMessage(bytes);
          if (message.kind !== "event") return transport.send(bytes);
          // The journal owns retransmission after a busy reply.
          if (
            !session.pending.some((e) =>
              e.clientEventId === message.clientEventId
            )
          ) {
            session.submit(message, "Pattern action");
          }
          return true;
        },
      },
      hasPendingReplay: () => session.pending.length > 0,
      onOutcome(outcome) {
        session.settle(outcome).catch((error) =>
          console.error("Cannot update saved actions", error)
        );
        if (outcome.kind === "refused" || outcome.kind === "rejected") {
          refused(outcome.reason);
        } else if (outcome.kind === "committed") {
          alert.remove();
        }
      },
      onError: report,
      onRenderIssues: (issues) =>
        console.warn("Pattern rendering issues", issues),
      onSubscriptionRefused: () =>
        report(new Error("Pattern subscription refused")),
    });
    host.subscribe(sub);
    return {
      socket,
      whenSettled: () => host.whenSettled(),
      close: () => host.close(),
      send: live.send.bind(live),
    };
  } catch (error) {
    socket.close();
    throw error;
  }
}
