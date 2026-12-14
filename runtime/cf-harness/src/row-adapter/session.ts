/** Drives a signed row socket with a scoped Open and structural descriptions. */

import { formatAddress } from "@commonfabric/row-client/address";
import {
  type Bytes,
  decodeControl,
  decodeDescription,
  decodeResolution,
  decodeServerMessage,
  decodeSettled,
  type Described,
  encodeControl,
  encodeDescription,
  encodeMessage,
  encodeOutcomeQuery,
  encodeResolution,
  type EventMessage,
  type FirstMessage,
  type FrameMessage,
  type KnownServerMessage,
  type ResolvedMessage,
  type SavePattern,
  SETTLED,
  type Settled,
  type SubscribeMessage,
  type Welcome,
} from "@commonfabric/row-client/protocol";

import { sessionSocket } from "../../../row-client/src/host/transport.ts";
import {
  didFromDigest,
  verifyPrincipalSignature,
} from "../../../row-client/src/identity/mod.ts";
import type { verifyAgentSession } from "./delegation.ts";

/** Resolution, description and row deliveries share one sequence. */
type Reply = KnownServerMessage | Described | ResolvedMessage | Settled;

/** Encodes the three CRAB session proof domains. */
function proof(
  domain: "open" | "welcome" | "renew",
  nonce: Bytes,
  suffix = "",
) {
  const text = new TextEncoder();
  return Uint8Array.of(
    ...text.encode("cf-row/" + domain + "\0"),
    ...nonce,
    ...text.encode(suffix),
  );
}

/** Opens the connection without disclosing its credential or transcript. */
export async function openSession(
  url: string,
  server: string,
  agent: ReturnType<typeof verifyAgentSession>,
  planHash?: string,
) {
  const base = url.replace(/\/$/, "");
  const socket = await sessionSocket(base, server).catch((cause) => {
    throw new Error(
      cause instanceof Error &&
        cause.message === "Invalid server description signature"
        ? "Row deployment DID mismatch or invalid signature at /.well-known/cf-server. Check --fabric-deployment."
        : "Cannot read a valid row server description at /.well-known/cf-server",
      { cause },
    );
  });
  socket.binaryType = "arraybuffer";
  const ready = Promise.withResolvers<Welcome>();
  const closed = Promise.withResolvers<void>();
  const pending = new Map<(reply: Reply) => void, (error: unknown) => void>();
  const nonce = crypto.getRandomValues(new Uint8Array(16));
  const { key } = agent;
  let seq = 0n;
  let request = 0;
  let state: "challenge" | "welcome" | "active" | "renewing" = "challenge";
  let failure: Error | undefined;
  let renewal: ReturnType<typeof setTimeout> | undefined;
  let offset = 0;

  /** Ends outstanding calls together when authority or the connection ends. */
  function stop(error: unknown) {
    failure ??= error instanceof Error
      ? error
      : new Error("Row session closed");
    clearTimeout(renewal);
    ready.reject(failure);
    for (const reject of pending.values()) reject(failure);
    pending.clear();
    socket.close();
  }

  /** Prevents local use of a closed, expired or revoked session. */
  function live() {
    if (failure) throw failure;
    try {
      agent.live();
    } catch (error) {
      stop(error);
      throw error;
    }
  }

  /** Renews with the server's one-use challenge before the lease expires. */
  function schedule(expires: bigint, challenge: Bytes) {
    const remaining = Number(expires) - (performance.now() + offset);
    if (!Number.isSafeInteger(Number(expires)) || remaining <= 0) {
      throw new Error("Invalid row lease");
    }
    state = "active";
    renewal = setTimeout(() => {
      try {
        live();
        state = "renewing";
        socket.send(encodeControl({
          kind: "renew",
          signature: key.sign(proof("renew", challenge)),
        }));
      } catch (error) {
        stop(error);
      }
    }, Math.min(2147483647, remaining / 2));
  }

  /** Only the agent signs, including when the first issuer supplies access. */
  function control(bytes: Bytes) {
    const m = decodeControl(bytes);
    if (m.kind === "closing" || m.kind === "refused") {
      throw new Error("Row session " + m.kind + " (" + m.reason + ")");
    }
    if (
      m.kind === "challenge" && state === "challenge" && m.identity === server
    ) {
      offset = Number(m.time) - performance.now();
      state = "welcome";
      socket.send(encodeControl({
        kind: "open",
        clientKind: "row",
        clientNonce: nonce,
        signingKey: key.did,
        understands: ["base"],
        requires: ["base"],
        chain: agent.chain,
        scope: agent.stated,
        signature: key.sign(
          proof("open", m.nonce, server + new URL(socket.url).host),
        ),
      }));
    } else if (
      m.kind === "welcome" && state === "welcome" &&
      m.principal === key.did &&
      verifyPrincipalSignature(
        server,
        proof("welcome", nonce, key.did),
        m.serverSignature,
      )
    ) {
      schedule(m.expires, m.renewalNonce);
      ready.resolve(m);
    } else if (m.kind === "renewed" && state === "renewing") {
      schedule(m.expires, m.renewalNonce);
    } else throw new Error("Unexpected row session control");
  }

  socket.onclose = () => {
    stop(new Error("Row session closed"));
    closed.resolve();
  };
  socket.onmessage = ({ data }) => {
    try {
      live();
      if (!(data instanceof ArrayBuffer)) {
        throw new Error("Expected binary delivery");
      }
      const bytes = new Uint8Array(data);
      if (bytes[5] >= 13 && bytes[5] <= 19) return control(bytes);
      if (state === "challenge" || state === "welcome") {
        throw new Error("Missing welcome");
      }
      const m = bytes[5] === SETTLED
        ? decodeSettled(bytes)
        : bytes[5] === 21
        ? decodeResolution(bytes)
        : bytes[5] === 23
        ? decodeDescription(bytes)
        : decodeServerMessage(bytes);
      if (m.kind === "unknown") return;
      if (m.kind === "describe" || m.kind === "resolve" || m.seq !== ++seq) {
        throw new Error("Unexpected row sequence");
      }
      for (const receive of pending.keys()) receive(m);
    } catch (error) {
      stop(error);
    }
  };

  /** Correlates replies without retaining unsolicited frames. */
  async function exchange<T>(
    bytes: Bytes,
    match: (reply: Reply) => T | undefined,
  ) {
    live();
    const answer = Promise.withResolvers<T>();
    const receive = (reply: Reply) => {
      const value = match(reply);
      if (value !== undefined) answer.resolve(value);
    };
    pending.set(receive, answer.reject);
    const timer = setTimeout(
      () => answer.reject(new Deno.errors.TimedOut("Row reply timed out")),
      agent.timeoutMs,
    );
    try {
      socket.send(bytes);
      return await answer.promise;
    } finally {
      clearTimeout(timer);
      pending.delete(receive);
    }
  }

  function close() {
    stop(new Error("Row session closed"));
    return closed.promise;
  }

  /** Resolves names once and pins subsequent operations to the permanent target. */
  async function select() {
    if (!agent.directory) throw new Error("Missing row directory target");
    const { space, entity } = agent.directory;
    if (agent.scope.spaces !== "all" && !agent.scope.spaces.includes(space)) {
      throw new Error("Row directory target unavailable");
    }
    const { hostname, port } = new URL(base);
    const address = formatAddress({
      authority: { host: hostname, port: port ? Number(port) : null },
      space,
      entity: entity === "~root"
        ? { kind: "root" }
        : entity === "~space"
        ? { kind: "spaceInstance" }
        : entity.startsWith("cfrow1:")
        ? { kind: "row", id: Uint8Array.fromHex(entity.slice(7)) }
        : { kind: "name", name: entity },
      tokens: [],
    });
    const requestId = ++request;
    const reply = await exchange(
      encodeResolution({ kind: "resolve", address, requestId }),
      (m) =>
        (m.kind === "resolved" || m.kind === "refusal") &&
          m.requestId === requestId
          ? m
          : undefined,
    );
    if (
      reply.kind !== "resolved" || reply.result.kind !== "found" ||
      reply.result.target.kind !== "instance" ||
      didFromDigest(Uint8Array.fromHex(reply.result.space)) !== space ||
      reply.result.canonical !== formatAddress({
          authority: { host: hostname, port: port ? Number(port) : null },
          space,
          entity: { kind: "row", id: Uint8Array.fromHex(reply.result.entity) },
          tokens: [],
        }) ||
      (planHash !== undefined && planHash !== reply.result.target.plan)
    ) throw new Error("Row directory target unavailable");
    return {
      space: reply.result.space,
      root: {
        instanceId: reply.result.entity,
        planHash: reply.result.target.plan,
        lineage: reply.result.target.lineage,
      },
    };
  }

  try {
    const welcome = await ready.promise;
    const { space, root } = await select();
    const spaceDid = didFromDigest(Uint8Array.fromHex(space));
    if (
      agent.scope.spaces !== "all" && !agent.scope.spaces.includes(spaceDid)
    ) {
      throw new Error("Row space unavailable");
    }
    const target = { space, instance: root.instanceId };

    /** Requests a baseline on the pinned instance. */
    const subscribe = async function (
      view: number,
      parameters: Bytes,
      options: Pick<SubscribeMessage, "once" | "projection" | "window">,
    ) {
      const subId = ++request;
      const reply = await exchange(
        encodeMessage({
          kind: "subscribe",
          subId,
          requestId: subId,
          ...target,
          view,
          parameters,
          heldPlanHashes: [],
          includeChanges: false,
          ...options,
        }),
        (m) =>
          (m.kind === "first" || m.kind === "refusal") &&
            m.requestId === subId && m.subId === subId
            ? m
            : undefined,
      );
      if (reply.kind !== "first") {
        throw new Error("Row subscription refused");
      }
      return reply;
    };

    // Configured single-space deployments release an interface only while
    // the caller holds demand for its root. The host supplies that view ID.
    const view = agent.directory?.rootViewId;
    const demand = view === undefined
      ? undefined
      : await subscribe(view, new Uint8Array(), {
        once: false,
        projection: [],
        window: { cursor: new Uint8Array(), count: 1 },
      });
    const requestId = ++request;
    const description = await exchange(
      encodeDescription({ kind: "describe", requestId, ...target }),
      (m) =>
        (m.kind === "described" || (m.kind === "refusal" && !m.subId)) &&
          m.requestId === requestId
          ? m
          : undefined,
    );
    if (demand) {
      socket.send(encodeMessage({ kind: "unsubscribe", subId: demand.subId }));
    }
    if (
      description.kind !== "described" ||
      description.planHash !== root.planHash ||
      description.lineage !== root.lineage
    ) {
      throw new Error("Missing or stale row description");
    }
    live();
    return {
      sessionId: nonce.toHex(),
      spaceDid,
      target,
      description,
      live,
      close,
      subscribe,
      retryWindowMs: welcome.retryWindowMs,

      /** Keeps one subscription until its consumer cancels or loses authority. */
      follow(
        view: number,
        parameters: Bytes,
        options: Pick<SubscribeMessage, "projection" | "window">,
      ) {
        live();
        const subId = ++request;
        let receive: (reply: Reply) => void;
        function release() {
          if (pending.delete(receive) && !failure) {
            socket.send(encodeMessage({ kind: "unsubscribe", subId }));
          }
        }
        return new ReadableStream<
          { message: FirstMessage | FrameMessage; subId: number }
        >({
          start(controller) {
            const fail = (error: unknown) => {
              release();
              controller.error(error);
            };
            receive = (m) => {
              if (
                (m.kind === "refusal" && m.subId === subId) ||
                (m.kind === "frame" &&
                  m.refusals?.some((r) => r.subId === subId))
              ) {
                fail(new Error("Row subscription refused"));
              } else if (
                (m.kind === "first" && m.subId === subId) ||
                (m.kind === "frame" && m.deltas.some((d) => d.subId === subId))
              ) {
                if (!controller.desiredSize) {
                  fail(new Error("Row subscription fell behind"));
                } else controller.enqueue({ message: m, subId });
              }
            };
            pending.set(receive, fail);
            try {
              socket.send(
                encodeMessage({
                  kind: "subscribe",
                  ...target,
                  subId,
                  requestId: subId,
                  view,
                  parameters,
                  heldPlanHashes: [],
                  includeChanges: false,
                  ...options,
                  once: false,
                }),
              );
            } catch (error) {
              fail(error);
            }
          },
          cancel: release,
        }, { highWaterMark: 64 });
      },

      /** Looks up a stable identity without issuing another write. */
      async outcome(site: string, clientEventId: string) {
        const requestId = ++request;
        const reply = await exchange(
          encodeOutcomeQuery({
            kind: "outcome",
            requestId,
            space,
            target: site,
            clientEventId,
          }),
          (m) =>
            (m.kind === "settled" || m.kind === "refusal") &&
              m.requestId === requestId
              ? m
              : undefined,
        );
        if (reply.kind !== "settled") throw new Error("Row outcome refused");
        if (
          reply.state.kind === "found" &&
          reply.state.outcome.clientEventId !== clientEventId
        ) throw new Error("Wrong row receipt");
        return reply.state;
      },

      /** Sends the exact source bundle with the caller's installation guard. */
      async save(
        input: Pick<
          SavePattern,
          "bundle" | "condition" | "clientEventId" | "lockMode"
        >,
      ) {
        const requestId = ++request;
        const reply = await exchange(
          encodeMessage({ ...input, kind: "save", space, requestId }),
          (m) =>
            (m.kind === "saved" || m.kind === "refusal") &&
              m.requestId === requestId
              ? m
              : undefined,
        );
        if (reply.kind !== "saved") throw new Error("Row save refused");
        if (
          reply.clientEventId !== undefined &&
          reply.clientEventId !== input.clientEventId
        ) throw new Error("Wrong save receipt");
        return reply;
      },

      /** Sends only the caller's event. Unrelated receipts remain private. */
      invoke(event: EventMessage) {
        return exchange(
          encodeMessage(event),
          (m) =>
            m.kind === "frame"
              ? m.outcomes.find((o) => o.clientEventId === event.clientEventId)
              : undefined,
        );
      },
    };
  } catch (error) {
    await close();
    throw error;
  }
}
