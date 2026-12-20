/**
 * Opens a canonical address and draws its compiled interface in an element
 * of the page, each mount with its own browser core and engine session.
 */

import {
  browserSupport,
  componentBindings,
  decodeClientMessage,
  decodeControl,
  decodeServerMessage,
  encodeControl,
  encodeMessage,
  type EndSession,
  type FileSession,
  fileSession,
  firstTransport,
  FrameReader,
  openWorkerCore,
  type Reason,
  type RendererOptions,
  RowClientHost,
  type ViewSubscription,
  WebSocketRowTransport,
  type Welcome,
} from "@commonfabric/client";
import {
  formatAddress,
  parseAddressStrict,
} from "@commonfabric/client/address";
import type { Described, ResolvedMessage } from "@commonfabric/client/protocol";

import { browserCoreCodec } from "../../../core/abi/browser-codec.ts";
import { registerComponents } from "../../../client/src/boot/components.ts";
import { guestSession } from "../../../client/src/guest/compiled.ts";
import { querySocketOutcome } from "../../../client/src/host/transport.ts";
import type { UnconfirmedAction } from "../../../client/src/host/pending-events.ts";
import type { HostTheme } from "../../../ui/src/v2/components/cf-theme/row.ts";
import { connectDevice } from "./connection.ts";
import type { DeviceIdentity } from "./device-identity.ts";
import {
  type Deployment,
  deviceSocket,
  RowSession,
  type VerifiedBuild,
} from "./reload.ts";

export type { HostTheme };

/** Requests for the embedding application. Only it may navigate or open a tab. */
type MountCallbacks =
  & Pick<
    RendererOptions,
    "onOpenAddress" | "onOpenExternalUrl" | "onTitleChange"
  >
  & {
    /** Host styling inherited by native controls and sandboxed guests. */
    theme?: HostTheme;
    /** Keeps a rehearsal branch alive from submission through its receipt. */
    onSubmit?: () => void;
    /** Refreshes the timeline after a pattern action commits. */
    onCommit?: () => void;
  };

/** The worker and core of a build, served from the page's own origin. */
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
  const socket = await deviceSocket(server);
  socket.binaryType = "arraybuffer";
  const ready = Promise.withResolvers<Welcome>();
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
          ["base", "presence"],
        );
        socket.send(encodeControl(proof.message));
        return;
      }
      if (control.kind === "welcome" && proof && !active) {
        proof.accept(control, socket);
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
      if (control.kind === "welcome") ready.resolve(control);
    } catch (error) {
      ready.reject(error);
      socket.close();
    }
  });
  return { socket, welcome: await ready.promise };
}

/**
 * Opens the engine while the directory resolves a possible interface.
 * Until a mount claims it, a refusal belongs only to this speculative
 * open. A route with no interface must not change the active session.
 */
export function prepareEngine(server: Deployment, device: DeviceIdentity) {
  let available = true;
  let terminal: EndSession | undefined;
  let forward: ((message: EndSession) => Promise<void>) | undefined;
  const pending = engine(server, device, (message) => {
    if (forward) return forward(message);
    terminal = message;
    return Promise.resolve();
  });
  // The directory can take longer than a refused handshake.
  pending.catch(() => {});
  return {
    claim(
      deployment: Deployment,
      identity: DeviceIdentity,
      end: (message: EndSession) => Promise<void>,
    ) {
      if (!available || server !== deployment || device !== identity) return;
      available = false;
      forward = end;
      if (terminal) void end(terminal);
      return pending.then((connection) => {
        if (terminal || connection.socket.readyState !== WebSocket.OPEN) {
          throw new Error("Engine connection closed");
        }
        return connection;
      });
    },
    close() {
      if (!available) return;
      available = false;
      pending.then(({ socket }) => socket.close(), () => {});
    },
  };
}

/** Waits for the session identifier before creating the worker and renderer. */
async function baseline(socket: WebSocket, sub: ViewSubscription) {
  if (socket.readyState !== WebSocket.OPEN) {
    throw new Error("Engine connection closed");
  }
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

/**
 * Renders one view subscription in `root` over its own engine session,
 * keeping pattern gestures in the session's journal through reconnect and
 * replacement. Returns nothing when `root` left the document or the session
 * asked for a fresh subscription before the first screen.
 *
 * `reconnect` opens another engine session under the device's current
 * statement and moves the view onto it without drawing it again: the view
 * subscribes from the positions it holds, and the old session closes.
 */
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
  callbacks: MountCallbacks = {},
  prepared?: ReturnType<typeof prepareEngine>,
) {
  // Each engine session reports its end until the view moves off it, so a
  // closing still queued on a replaced session cannot end the view.
  const forward = () => {
    let retired = false;
    return {
      end: (message: EndSession) => retired ? Promise.resolve() : end(message),
      retire() {
        retired = true;
      },
    };
  };
  let reporting = forward();
  const { socket, welcome: first } = await (
    prepared?.claim(server, device, reporting.end) ??
      engine(server, device, reporting.end)
  );
  const live = new WebSocketRowTransport();
  let current = socket;
  let welcome = first;
  let closed = false;
  let worker: ReturnType<typeof openWorkerCore> | undefined;
  try {
    const { first: screen, bytes, request } = await baseline(socket, sub);
    const identifiers = new FrameReader(screen.identifiers, "payload");
    const sessionId = identifiers.identifier();
    if (
      identifiers.text() !== device.principal ||
      identifiers.identifier() !== sub.space ||
      identifiers.identifier() !== sub.instance
    ) {
      throw new Error("Unexpected pattern subscription target");
    }
    if (!root.isConnected || !await session.receive(sub.space, screen)) {
      socket.close();
      return;
    }
    registerComponents();
    live.connect(socket);
    const transport = firstTransport(request, bytes, live);
    worker = openWorkerCore(
      new URL(assets.wasm, location.origin),
      new URL(assets.worker, location.origin),
    );
    // Each request carries the token of the session the view is on now.
    const currentFiles = (instance: string): FileSession => ({
      upload: (file, signal) =>
        fileSession(server.base, welcome.token.toHex(), sub.space, instance)
          .upload(
            file,
            signal,
          ),
      read: (location, signal) =>
        fileSession(server.base, welcome.token.toHex(), sub.space, instance)
          .read(
            location,
            signal,
          ),
    });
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
    const guests = guestSession(
      server.base,
      sub.space,
      device.principal,
      () => welcome,
      report,
    );
    const provider = document.createElement("cf-theme");
    // A previous build may have registered the element in this document.
    const setTheme = (theme?: HostTheme) => {
      if (
        "setHostTheme" in provider &&
        typeof provider.setHostTheme === "function"
      ) {
        provider.setHostTheme(theme);
      } else if (theme) {
        throw new Error("The registered cf-theme does not support host themes");
      }
    };
    setTheme(callbacks.theme);
    let recovery: Promise<void> | undefined;
    const host = new RowClientHost({
      document,
      root: provider,
      sessionId,
      core: worker.core,
      releaseCore: worker.close,
      codec: browserCoreCodec,
      confirmReview: (review) =>
        device.reviewPattern(() => Promise.resolve(review)),
      renderer: {
        onOpenAddress(address, newTab) {
          if (!closed && root.isConnected) {
            callbacks.onOpenAddress?.(address, newTab);
          }
        },
        onOpenExternalUrl(url) {
          if (!closed && root.isConnected) {
            callbacks.onOpenExternalUrl?.(url);
          }
        },
        onTitleChange(title) {
          if (!closed && root.isConnected) callbacks.onTitleChange?.(title);
        },
        onSpaceAct,
        components: componentBindings,
        guests,
        files: sub.instance && sub.branch === undefined
          ? currentFiles(sub.instance)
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
        get welcome() {
          return welcome;
        },
        send(bytes) {
          const message = decodeClientMessage(bytes);
          if (message.kind !== "event") return transport.send(bytes);
          // The journal owns retransmission after a busy reply.
          if (
            !session.pending.some((e) =>
              e.clientEventId === message.clientEventId
            )
          ) {
            // The core supplies the binding. This mount owns its branch.
            callbacks.onSubmit?.();
            session.submit(
              sub.branch === undefined
                ? message
                : { ...message, branch: sub.branch },
              "Pattern action",
            );
          }
          return true;
        },
      },
      recoverEvents(recovered) {
        recovery = session.reconnected(recovered);
        return recovery;
      },
      hasPendingReplay: (wake) => session.hasPendingReplay(wake),
      onOutcome(outcome) {
        session.settle(outcome).catch((error) =>
          console.error("Cannot update saved actions", error)
        );
        if (outcome.kind === "refused" || outcome.kind === "rejected") {
          refused(outcome.reason);
        } else if (outcome.kind === "committed") {
          alert.remove();
          callbacks.onCommit?.();
        }
      },
      onError: report,
      onRenderIssues: (issues) =>
        console.warn("Pattern rendering issues", issues),
      onSubscriptionRefused: () =>
        report(new Error("Pattern subscription refused")),
    });
    host.subscribe(sub);
    root.replaceChildren(provider);
    return {
      /** The socket of the session the view is on now. */
      get socket() {
        return current;
      },
      setTheme,
      whenSettled: () => host.whenSettled(),
      close: () => {
        closed = true;
        reporting.retire();
        alert.remove();
        provider.remove();
        return host.close();
      },
      send: live.send.bind(live),
      async reconnect() {
        const replacing = forward();
        const next = await engine(server, device, replacing.end);
        if (closed) {
          next.socket.close();
          throw new Error("Row session closed");
        }
        reporting.retire();
        reporting = replacing;
        current = next.socket;
        guests.retire();
        welcome = next.welcome;
        // The transport closes the previous socket and the host subscribes
        // again from its positions.
        live.connect(next.socket);
        await recovery;
        return next.socket;
      },
    };
  } catch (error) {
    worker?.close();
    socket.close();
    throw error;
  }
}

/** A view `mountPattern` drew. */
type Mounted = NonNullable<Awaited<ReturnType<typeof mountPattern>>>;

/** A resolved address's target, as the directory returns it. */
export type ResolvedTarget = Extract<
  ResolvedMessage["result"],
  { kind: "found" }
>;

/**
 * Returns the subscription that draws the interface of a resolved target, or
 * nothing when its plan exports no interface there.
 */
export function interfaceView(
  result: ResolvedTarget,
  description: Described,
): ViewSubscription | undefined {
  const designation = result.target;
  const ui = description.exports.find((e) =>
    e.name === "[UI]" && e.kind !== "verb" &&
    (designation.kind === "instance" ||
      designation.kind === "row" && !!designation.instance ||
      designation.kind === "export" && designation.export === e.id)
  );
  if (!ui) return;
  return {
    space: result.space,
    instance: designation.kind === "row" ? designation.instance : result.entity,
    view: ui.id,
    subId: 1,
    parameters: new Uint8Array(),
    window: { cursor: new Uint8Array(), count: 65536 },
    includeChanges: false,
  };
}

/** What ended a mount. */
export type MountEnd =
  /** The caller closed it. */
  | { kind: "closed" }
  /**
   * The server ended the session and the mount opens no other: an
   * `authority` closing when the device's delegation expired or was revoked,
   * or a refusal: `authentication` for a chain that does not hold,
   * `unavailable`, or `features`.
   */
  | { kind: "ended"; message: EndSession }
  /**
   * The deployment requires a newer build, which is verified here. The host
   * serves it and mounts again with `journal`, which sends the actions saved
   * under it again. `unconfirmed` lists actions that could not be saved.
   */
  | {
    kind: "update";
    build: VerifiedBuild;
    journal: string;
    unconfirmed: readonly UnconfirmedAction[];
  }
  /**
   * Opening the address again failed, or the element left the page while
   * the mount opened it.
   */
  | { kind: "failed"; error: unknown };

/** What a mount needs besides its element and address. */
export interface MountOptions extends MountCallbacks {
  /** The row server, which may be on another origin than the page. */
  deployment: Deployment;

  /** The device every session of the mount signs with. */
  device: DeviceIdentity;

  /** The build's worker and core, served from the page's own origin. */
  assets: PatternAssets;

  /**
   * Receives a failure that does not end the mount, such as a render error.
   * It defaults to `reportError`.
   */
  onError?: (error: unknown) => void;

  /**
   * Names the journal of actions not yet confirmed. A mount given the
   * journal of a mount that ended with `update` sends the actions saved
   * there again. It defaults to a name of the mount's own.
   */
  journal?: string;
}

/** A compiled interface drawn in an element of the page. */
export interface Mount {
  /** Settles with what ended the mount. */
  readonly ended: Promise<MountEnd>;

  /** The name of the mount's journal. */
  readonly journal: string;

  /**
   * Resolves once the view has applied what the server has sent. It rejects
   * while the mount is opening its view again, until the new view is drawn.
   */
  whenSettled(): Promise<void>;

  /** Replaces host defaults for the current view and future subscriptions. */
  setTheme(theme?: HostTheme): void;

  /** Ends the mount's sessions and empties its element. */
  close(): Promise<void>;
}

/**
 * Opens `address` on `options.deployment` as `options.device`, and draws the
 * interface it designates in `element`. An address that names only a space
 * opens the space's root. The mount leaves the page's location, history and
 * title alone. Beyond `element`, it defines the custom elements patterns
 * draw with, unless the page has, and shows a pattern's review in a dialog
 * on the page. Several mounts can share a page.
 *
 * A renewed delegation moves the view onto a session under the new statement
 * and keeps what it has drawn, focus and text not yet committed included. A
 * lost connection, a session the server did not renew, and a server restart
 * each open the address again on new sessions and draw it again. Either way
 * the journal checks unconfirmed actions and retries eligible ordinary
 * writes under their original identifiers. Reviewed actions require a fresh
 * gesture after a conclusive miss. Any other end of a session ends the
 * mount, and `ended` says why, also when the server refused the first session.
 *
 * @throws Error when the address is on another deployment, the element is
 * not in a page, the server cannot be reached, or the address resolves to
 * nothing or to no interface.
 */
export async function mountAddress(
  element: HTMLElement,
  address: string,
  options: MountOptions,
): Promise<Mount> {
  const { deployment, device, assets } = options;
  const report = options.onError ?? reportError;
  const journal = options.journal ?? crypto.randomUUID();
  const target = parseAddressStrict(address);
  const space = target.space;
  if (!space || !address.startsWith("cf://" + deployment.base.host + "/")) {
    throw new Error("The address is not on this deployment");
  }
  if (!element.isConnected) throw new Error("The element is not in a page");
  const view = target.entity
    ? address
    : formatAddress({ ...target, entity: { kind: "root" }, tokens: [] });
  const ended = Promise.withResolvers<MountEnd>();
  let pattern: Mounted | undefined;
  let theme = options.theme;
  // The number of renewals the current pattern's session opened after.
  let chain = 0;
  let renewals = 0;
  let renewing = false;
  let done = false;
  let ending = false;
  let restartDelay: number | undefined;
  let unconfirmed: readonly UnconfirmedAction[] = [];

  function release() {
    const active = pattern;
    pattern = undefined;
    active?.close().catch(report);
  }

  function finish(end: MountEnd) {
    if (done) return;
    done = true;
    stopRenewals();
    session.close();
    release();
    element.replaceChildren();
    ended.resolve(end);
  }

  function end(message: EndSession) {
    if (done || ending) return Promise.resolve();
    // The engine closes its socket after each of these, and the mount opens
    // the address again: after the interval a restart asks for, at once for
    // a lease the server did not renew, and at once for a chain a renewal
    // already replaced.
    if (message.kind === "closing") {
      if (message.reason === "restart") {
        restartDelay = message.retryAfterMs ?? 0;
        return Promise.resolve();
      }
      if (
        message.reason === "expired" ||
        message.reason === "authority" && chain !== renewals
      ) return Promise.resolve();
    }
    ending = true;
    return session.end(message).then(
      (replacing) => {
        if (!replacing) finish({ kind: "ended", message });
      },
      (error) => finish({ kind: "failed", error }),
    );
  }

  /** Boots the session, again after each restart the server announces. */
  async function open() {
    while (!done && !ending) {
      const delay = restartDelay;
      restartDelay = undefined;
      if (delay) await new Promise((resolve) => setTimeout(resolve, delay));
      if (done || ending) return;
      try {
        await session.boot();
        return;
      } catch (error) {
        if (restartDelay === undefined) throw error;
      }
    }
  }

  function reopen() {
    release();
    open().catch((error) => finish({ kind: "failed", error }));
  }

  /** Opens the address again when the socket the view is on closes. */
  function watch(active: Mounted, socket: WebSocket) {
    socket.addEventListener("close", () => {
      // A renewal in progress decides: it moves the view or opens it again.
      if (
        pattern === active && active.socket === socket && !renewing &&
        !done && !ending
      ) reopen();
    }, { once: true });
  }

  /**
   * Moves the view onto a session under the device's newest statement and
   * keeps what it has drawn. When that session cannot open, the view opens
   * the address again from the start.
   */
  function renew(active: Mounted) {
    const renewal = renewals;
    renewing = true;
    active.reconnect().then(
      (socket) => {
        renewing = false;
        if (pattern !== active || done || ending) return;
        chain = renewal;
        watch(active, socket);
        if (renewal !== renewals) renew(active);
      },
      (error) => {
        renewing = false;
        if (pattern !== active || done || ending) return;
        report(error);
        reopen();
      },
    );
  }

  const session = new RowSession(
    deployment,
    device.principal,
    journal,
    {
      connect: () => Promise.resolve(),
      async subscribeFresh() {
        if (done || ending) return;
        release();
        const renewal = renewals;
        const connection = await connectDevice(deployment, device, space, end);
        let sub: ViewSubscription | undefined;
        try {
          const result = await connection.driver.resolve(view);
          if (result.kind === "unavailable") {
            throw new Error("Server unavailable");
          }
          if (result.kind === "notFound") throw new Error("Address not found");
          sub = interfaceView(
            result,
            await connection.driver.describe(
              result.target.kind === "row" && result.target.instance ||
                result.entity,
            ),
          );
        } finally {
          connection.socket.close();
        }
        if (!sub) throw new Error("The address has no interface to draw");
        const openingTheme = theme;
        const active = await mountPattern(
          element,
          sub,
          assets,
          deployment,
          device,
          session,
          end,
          report,
          undefined,
          { ...options, theme },
        );
        if (!active) {
          // A fresh subscription the session asked for mounted instead,
          // unless the element left the page.
          if (!pattern && !element.isConnected) {
            finish({
              kind: "failed",
              error: new Error("The element left the page"),
            });
          }
          return;
        }
        if (done || ending) {
          await active.close();
          return;
        }
        if (theme !== openingTheme) active.setTheme(theme);
        pattern = active;
        chain = renewal;
        watch(active, active.socket);
        // A renewal during the handshake left this session on the old chain.
        if (renewal !== renewals) renew(active);
      },
      report,
      queryOutcome(event) {
        if (!pattern) throw new Error("Missing active pattern");
        return querySocketOutcome(pattern.socket, event);
      },
      send: (bytes) => pattern?.send(bytes) ?? false,
      discard() {
        release();
        element.replaceChildren();
      },
      replace(build) {
        finish({ kind: "update", build, journal, unconfirmed });
      },
      warn(actions, proceed) {
        unconfirmed = actions;
        proceed();
      },
    },
  );
  // The server ends a session at the expiry of the chain it opened with, so
  // a renewal moves the view to a session under the new statement.
  const stopRenewals = device.onRenewed(() => {
    renewals++;
    if (pattern && !renewing && !done && !ending) renew(pattern);
  });
  try {
    await open();
  } catch (error) {
    // A session the server ended while opening reports through `ended`.
    if (!ending) {
      finish({ kind: "failed", error });
      throw error;
    }
    await ended.promise;
  }
  return {
    ended: ended.promise,
    setTheme(next) {
      theme = next;
      pattern?.setTheme(next);
    },
    journal,
    whenSettled: () =>
      pattern?.whenSettled() ?? Promise.reject(new Error("Not mounted")),
    async close() {
      const active = pattern;
      finish({ kind: "closed" });
      await active?.close();
    },
  };
}
