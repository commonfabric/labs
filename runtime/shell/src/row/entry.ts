/** Browser entry for canonical row addresses and fragment-only invitations. */

import {
  Backoff,
  browserDeployment,
  connectDevice,
  type Deployment,
  describeSettled,
  type DeviceConnection,
  DeviceHandshakeInterrupted,
  didFromDigest,
  ensurePersonalRoot,
  installBrowserSignOut,
  invokeSettled,
  lookupSettled,
  mintPersona,
  mountPattern,
  type PatternAssets,
  type RecordStatement,
  type RowSession,
  spaceDigest,
  verifiedBuild,
} from "@commonfabric/lib-shell/row";
import { newestBuild, type SignedDescription } from "@commonfabric/client";
import { parseAddressStrict } from "@commonfabric/client/address";
import { binaryRecords } from "@commonfabric/client/host";
import {
  type Bytes,
  decodeClientMessage,
  type EndSession,
  type ResultValue,
  spaceArguments,
  spaceVerbs,
} from "@commonfabric/client/protocol";

import {
  type DeviceLinkFragment,
  looksLikeDeviceLink,
} from "../lib/device-link.ts";
import { buildAssets, importMainModule } from "./build-module.ts";
import { action, element } from "./controls.ts";
import { embeddingBuild } from "./embed-bridge.ts";
import { consumeRowJoin, type InvitationClient } from "./join-link.ts";
import { joinRowSpace, pendingJoin, resumeRun } from "./leave.ts";
import {
  openExternalUrl,
  pageParameters,
  readLocation,
  rowLocation,
  showRowPath,
} from "./location.ts";
import { committed, previewInvitation, reviewRows } from "./members.ts";
import { type Connect, membershipTarget } from "./membership.ts";
import {
  directoryFor,
  displayPanels,
  localSpace,
  type Panels,
  registrationStatus,
} from "./panels.ts";
import { deviceLogin, promptRoot } from "./sign-in.ts";
import { proposeSpaceAct } from "./space-act.ts";
import { installTheme } from "./theme.ts";
import {
  bootRowShell,
  type Runtime,
  startSession,
} from "./update-controller.ts";

// Embedding applications can serve the same verified inventory independently.
export { embeddingBuild };

type ActionView = Pick<
  NonNullable<Awaited<ReturnType<typeof mountPattern>>>,
  "send" | "owns" | "matches"
>;

/** Prefer the issuing view. After a restart only the saved target remains. */
export function sendRowAction(
  bytes: Bytes,
  pattern: ActionView | undefined,
  driver: Pick<DeviceConnection["driver"], "invoke">,
  inline: Iterable<ActionView> = [],
) {
  const event = decodeClientMessage(bytes);
  if (event.kind !== "event") throw new Error("Expected a journaled action");
  if (pattern?.owns(event.clientEventId)) return pattern.send(bytes);
  const views = [...inline];
  const target = views.find((p) => p.owns(event.clientEventId)) ??
    views.find((p) => p.matches(event.space, event.instance)) ?? pattern;
  return target ? target.send(bytes) : driver.invoke(event);
}

/** Returns the server identity pinned by the page, when present. */
function deploymentPin() {
  return document.querySelector<HTMLMetaElement>("meta[name=server]")
    ?.content || undefined;
}

/** The signed statement includes both principals and the delegation ID. */
function sameStatement(a: Uint8Array, b: Uint8Array) {
  return a.length === b.length && a.every((byte, i) => byte === b[i]);
}

/** Home must show the full statement and explicitly rule out revocation. */
export function matchesDelegation(
  pending: Bytes,
  stored: ResultValue | undefined,
  revoked: ResultValue | undefined,
) {
  return stored?.kind === "bytes" && sameStatement(stored.value, pending) &&
    revoked?.kind === "bool" && !revoked.value;
}

/** Keeps a newly linked device recoverable until Home confirms its grant. */
async function pendingDelegation(server: Deployment) {
  const statementKey = "cf.row.delegation." + server.identity;
  const statements = binaryRecords();
  const legacy = localStorage.getItem(statementKey);
  if (legacy !== null) {
    await statements.update(
      statementKey,
      (prior) => prior ?? Uint8Array.fromBase64(legacy),
    );
    localStorage.removeItem(statementKey);
  }

  const save: RecordStatement = async (_verb, bytes) => {
    await statements.write(statementKey, bytes);
  };

  async function register(record: RecordStatement) {
    const statement = await statements.read(statementKey);
    if (statement instanceof Uint8Array) {
      await record("record-delegation", statement.slice());
      try {
        await statements.update(
          statementKey,
          (current) =>
            current instanceof Uint8Array && sameStatement(current, statement)
              ? undefined
              : current,
        );
      } catch {
        return true;
      }
    }
    return false;
  }

  return { save, register };
}

/** Records a signed device change, including a retry after a lost receipt. */
async function recordStatement(
  server: Deployment,
  conn: DeviceConnection,
  verb: Parameters<RecordStatement>[0],
  bytes: Bytes,
) {
  const { driver } = conn;
  const [instance] = await Promise.all([
    lookupSettled(() => driver.spaceInstance()),
    verb === "record-delegation" ? ensurePersonalRoot(server, conn) : undefined,
  ]);
  await storeStatement(driver, instance, verb, bytes);
}

/**
 * Stores a delegation or its revocation in Home, waiting while Home is moving
 * or waking. Returns also if Home already holds the same delegation.
 */
export async function storeStatement(
  driver: DeviceConnection["driver"],
  instance: string,
  verb: Parameters<RecordStatement>[0],
  bytes: Bytes,
) {
  const outcome = await invokeSettled(
    driver,
    driver.event(
      verb === "record-delegation"
        ? spaceVerbs.recordDelegation
        : spaceVerbs.revokeDelegation,
      spaceArguments(new Map([[1, { kind: "bytes", value: bytes }]])),
      undefined,
      { instance },
    ),
  );
  // Navigation can lose a receipt after Home commits. The guard only
  // confirms that the ID is taken, so check what Home actually stored.
  if (
    verb === "record-delegation" && outcome.kind === "refused" &&
    outcome.reason.class === "guard"
  ) {
    const api = await describeSettled(driver, instance);
    for await (const { fields } of reviewRows(driver, api, instance, 14)) {
      if (
        matchesDelegation(bytes, fields.get(3)?.value, fields.get(4)?.value)
      ) return;
    }
  }
  committed(outcome);
}

/** Links or restores a device for an independently hosted pattern mount. */
export async function signInForMount(server: Deployment) {
  installTheme();
  const pending = await pendingDelegation(server);
  const login = deviceLogin();
  const end = () => Promise.resolve();
  const { device, connection } = await login.authenticate(
    server,
    pending.save,
    end,
  );
  let enrollment = connection;
  try {
    await pending.register(async (verb, bytes) => {
      enrollment ??= await connectDevice(server, device, device.principal, end);
      await recordStatement(server, enrollment, verb, bytes);
    });
    if (!device.initialPersona) return device;
    enrollment ??= await connectDevice(server, device, device.principal, end);
    const home = await directoryFor(
      () => Promise.resolve(enrollment!),
      device.principal,
      device.principal,
      server.base.host,
    );
    const profile = (await home.personas()).find((p) =>
      p.principal === device.initialPersona
    );
    if (!profile) throw new Error("Profile unavailable");
    return device.asPersona({
      principal: profile.principal,
      control: Uint8Array.fromBase64(profile.control),
    });
  } finally {
    enrollment?.socket.close();
  }
}

/** One invitation and one authenticated principal for its preview and redemption. */
function invitationClient(
  authority: string,
  session: () => Promise<{ principal: string; connect: Connect }>,
  joined: (root: string) => void,
): InvitationClient & {
  interrupted(
    address: string,
    invitationId: string,
    instance?: string,
  ): Promise<boolean>;
} {
  let previewedInstance: string | undefined;
  let resumeId: string | undefined;
  async function open(address: string) {
    const { space } = parseAddressStrict(address);
    if (!space || !address.startsWith("cf://" + authority + "/")) {
      throw new Error("Unsupported deployment");
    }
    const { principal, connect } = await session();
    const remote = await connect(space);
    const home = () => directoryFor(connect, principal, principal, authority);
    return { principal, remote, home, space };
  }
  return {
    async interrupted(address, invitationId, instance) {
      // Home can confirm a previous join even when its single use is spent.
      const { remote, principal, home, space } = await open(address);
      const run = await pendingJoin(
        await home(),
        space,
        instance,
        invitationId,
        true,
      );
      if (!run) return false;
      const target = membershipTarget(
        remote.driver,
        principal,
        authority,
        space,
        run.instance,
      );
      const entry = await target.me();
      if (!entry || entry.membershipId === run.membershipId) return false;
      previewedInstance = run.instance;
      resumeId = run.id;
      return true;
    },
    async preview({ address, instance, arguments: { secret, invitationId } }) {
      const { remote } = await open(address);
      const terms = await previewInvitation(
        remote,
        instance,
        invitationId,
        secret,
      );
      previewedInstance = terms.instance;
      return terms;
    },
    async join(
      { address, instance: route, arguments: { secret, invitationId } },
    ) {
      const { remote, principal, home, space } = await open(address);
      const directory = await home();
      const target = async (instance?: string) => {
        const id = instance ??
          (await previewInvitation(remote, route, invitationId, secret))
            .instance;
        return membershipTarget(remote.driver, principal, authority, space, id);
      };
      if (resumeId && previewedInstance) {
        // The resume button only records the grant the preview observed.
        const result = await resumeRun(
          directory,
          await target(previewedInstance),
          resumeId,
        );
        if (result !== "complete") throw new Error("Membership unconfirmed");
      } else {
        await joinRowSpace(
          { did: space, instance: route ?? previewedInstance, open: target },
          directory,
          invitationId,
          secret,
        );
      }
      joined(address.replace(/~space$/, "~root"));
    },
  };
}

/** Opens an invitation on a host with its own page and navigation. */
export function invitationForMount(
  server: Deployment,
  initialUrl: string,
  joined: (root: string) => void,
) {
  let device: Awaited<ReturnType<typeof signInForMount>> | undefined;
  let socket: WebSocket | undefined;
  let closed = false;
  const { connect } = identityConnections(async (did) => {
    if (!device) throw new Error("Sign in first");
    const connection = await connectDevice(
      server,
      device,
      did,
      () => Promise.resolve(),
    );
    socket = connection.socket;
    return connection;
  }, () => closed);
  const client = invitationClient(
    server.base.host,
    async () => {
      device ??= await signInForMount(server);
      return { principal: device.principal, connect };
    },
    joined,
  );
  const link = consumeRowJoin(client, globalThis, initialUrl);
  if (!link) return;
  if (!link.address.startsWith("cf://" + server.base.host + "/")) {
    link.cancel();
    throw new Error("Unsupported deployment");
  }
  function close() {
    closed = true;
    socket?.close();
    link?.release();
  }
  globalThis.addEventListener("pagehide", close, { once: true });
  return {
    address: link.address,
    expiresAt: link.expiresAt,
    cancel() {
      link.cancel();
      close();
    },
    async preview() {
      if (
        await client.interrupted(link.address, link.invitationId, link.instance)
      ) return;
      return await link.preview();
    },
    async join() {
      try {
        await link.join();
      } finally {
        close();
      }
    },
  };
}

/** Pins a same-origin deployment before sending a device proof. */
async function deployment(initial?: SignedDescription): Promise<Deployment> {
  const server = await browserDeployment(
    new URL(location.origin),
    deploymentPin(),
    initial,
  );
  spaceDigest(server.identity);
  return server;
}

/** Shares an in-flight handshake and its space drivers for one active identity. */
export function identityConnections<
  T extends Pick<DeviceConnection, "driver" | "socket">,
>(
  open: (did: string) => Promise<T>,
  closed: () => boolean,
) {
  let directory: Promise<T> | undefined;
  const spaces = new Map<string, T>();

  function retire() {
    directory = undefined;
    spaces.clear();
  }

  /** All directory operations for the active device share one lease. */
  async function connect(did: string) {
    if (closed()) throw new Error("Session closed");
    const cached = spaces.get(did);
    if (cached) return cached;
    const space = spaceDigest(did);
    if (!directory) {
      const opening = open(did);
      directory = opening;
      const onClose = () => {
        if (directory === opening) retire();
      };
      opening.then(({ socket }) => {
        if (closed() || directory !== opening) socket.close();
        else socket.addEventListener("close", onClose, { once: true });
      }, onClose);
    }
    const pending = directory;
    const connection = await pending;
    if (closed() || pending !== directory) {
      throw new Error("Session closed");
    }
    const existing = spaces.get(did);
    if (existing) return existing;
    const scoped = { ...connection, driver: connection.driver.forSpace(space) };
    spaces.set(did, scoped);
    return scoped;
  }

  return { connect, retire };
}

/** Only a direct pattern route can run ahead of Home on this identity. */
export function openingAddress(
  route: ReturnType<typeof readLocation> | "personal" | undefined,
  principal: string,
) {
  if (!route || route === "personal" || route.panel) return;
  const did = localSpace(route.address);
  if (did === principal) return;
  return parseAddressStrict(route.address).entity
    ? route.address
    : `cf://${location.host}/${did}/~root`;
}

/** Handles terminal messages from every socket through the tab's one journal. */
async function browserRuntime(
  server: Deployment,
  login: ReturnType<typeof deviceLogin>,
  route?: ReturnType<typeof readLocation> | "personal",
  assets?: PatternAssets,
) {
  const page: typeof globalThis & { commonfabric?: Record<string, unknown> } =
    globalThis;
  let session: RowSession;
  let primary: DeviceConnection;
  let title: string | undefined;
  let pattern: Awaited<ReturnType<typeof mountPattern>>;
  const inlinePatterns = new Set<
    NonNullable<Awaited<ReturnType<typeof mountPattern>>>
  >();
  const patternAssets = async (): Promise<PatternAssets> => ({
    ...(assets ?? buildAssets(await verifiedBuild(server, "startup"))),
    guestHolder: "/.guest",
  });
  let activeSettled: (() => Promise<void>) | undefined;
  let panels: Panels | undefined;
  function release() {
    // An untouched preview needs its discard sent before the socket closes.
    const drawn = panels;
    panels = undefined;
    drawn?.close().catch(report);
    inlinePatterns.clear();
    closePattern()?.catch(report);
  }
  function closePattern() {
    const active = pattern;
    pattern = undefined;
    if (active) {
      const api = page.commonfabric;
      if (api && api.viewSettled === activeSettled) delete api.viewSettled;
      activeSettled = undefined;
      return active.close();
    }
  }
  let stopped = false;
  let ending = false;
  let restartDelay: number | undefined;
  // An unavailable server is no end while the page tries again. Attempts can
  // overlap when a new connection closes at once.
  const recovering = new Set<symbol>();
  const backoff = new Backoff();
  const pending = await pendingDelegation(server);
  const legacyKey = "cf.row.persona." + server.identity;
  const selectionKey = (root: string) => legacyKey + "." + root;
  const previous = sessionStorage.getItem(legacyKey);
  let personal = route === "personal";
  let personaKey = "";
  const signOut = route && installBrowserSignOut(() => {
    sessionStorage.removeItem(legacyKey);
    if (personaKey) sessionStorage.removeItem(personaKey);
    if (personal) history.replaceState(null, "", "/");
  });
  // The root session can be needed to select a separate persona.
  const firstView = (active: { principal: string }) =>
    previous || sessionStorage.getItem(selectionKey(active.principal))
      ? undefined
      : openingAddress(route, active.principal);
  const { device: rootDevice, connection: enrolled } = await login.authenticate(
    server,
    pending.save,
    end,
    firstView,
  );
  personaKey = selectionKey(rootDevice.principal);
  const requestedPersona = sessionStorage.getItem(personaKey) ??
    previous ?? rootDevice.initialPersona;
  let initial = enrolled;
  const connectRoot = (did: string, address?: string) => {
    const linked = initial;
    initial = undefined;
    return linked?.socket.readyState === WebSocket.OPEN
      ? Promise.resolve(linked)
      : connectDevice(server, rootDevice, did, end, address);
  };
  let device = rootDevice;
  if (requestedPersona && requestedPersona !== rootDevice.principal) {
    let conn: DeviceConnection | undefined;
    try {
      conn = await connectRoot(rootDevice.principal);
      const rootHome = await directoryFor(
        () => Promise.resolve(conn!),
        rootDevice.principal,
      );
      const saved = (await rootHome.personas()).find((p) =>
        p.principal === requestedPersona
      );
      if (saved) {
        const control = Uint8Array.fromBase64(saved.control);
        const restore = (readsFor?: Bytes) =>
          rootDevice.asPersona({
            principal: saved.principal,
            control,
            readsFor,
          });
        try {
          device = restore(
            saved.readsFor ? Uint8Array.fromBase64(saved.readsFor) : undefined,
          );
        } catch (error) {
          if (!saved.readsFor) throw error;
          try {
            const refreshed = await rootDevice.issueReadsFor(
              saved.principal,
              promptRoot,
            );
            await rootHome.updatePersonaReadsFor(
              saved.principal,
              refreshed.toBase64(),
            );
            device = restore(refreshed);
          } catch {
            // If renewal is declined, fall back to the persona without reads-for.
            try {
              device = restore();
            } catch (error) {
              sessionStorage.removeItem(personaKey);
              throw error;
            }
          }
        }
      } else {
        sessionStorage.removeItem(personaKey);
        sessionStorage.removeItem(legacyKey);
        if (rootDevice.initialPersona) throw new Error("Profile unavailable");
      }
    } finally {
      conn?.socket.close();
    }
  }
  // Keep a tab's active persona through an upgrade only after checking its control.
  if (previous) {
    if (previous === device.principal) {
      sessionStorage.setItem(personaKey, previous);
    }
    sessionStorage.removeItem(legacyKey);
  }
  const principal = device.principal;
  if (route === "personal") {
    history.replaceState(
      history.state,
      "",
      rowLocation(new URL(location.href), {
        address: `cf://${location.host}/${principal}/~root`,
        embed: false,
      }),
    );
  }
  const current = route === "personal"
    ? readLocation(new URL(location.href))
    : route;
  if (current) {
    personal = !current.embed && localSpace(current.address) === principal;
  }
  // A framed page has no URL that a person can see or copy.
  const urlParameters = current && !current.embed && self === top
    ? pageParameters(
      current,
      (url) => history.replaceState(history.state, "", url),
    )
    : undefined;
  if (urlParameters) {
    // Only a person or a link in the page raises this event. Where the
    // pattern uses the fragment, another one opens as another link does.
    globalThis.addEventListener("hashchange", ({ newURL }) => {
      const url = new URL(newURL);
      if (!looksLikeDeviceLink(url.hash) && urlParameters.moved(url)) {
        location.reload();
      }
    });
  }
  async function end(message: EndSession) {
    if (ending || stopped) return;
    if (recovering.size && message.reason === "unavailable") {
      restartDelay = message.retryAfterMs;
      throw new DeviceHandshakeInterrupted("Server unavailable");
    }
    if (!session) {
      // Initial enrollment can require an update before a principal or
      // journal has been selected. No pending actions have been opened yet.
      if (
        message.reason === "update-required" || message.reason === "features"
      ) {
        const build = await verifiedBuild(server, "startup");
        history.replaceState({
          cfTab: history.state?.cfTab ?? crypto.randomUUID(),
          cfUpdate: build.manifest.identifier,
        }, "");
        location.reload();
      }
      return;
    }
    if (
      current && pattern && message.kind === "closing" &&
      (message.reason === "restart" || message.reason === "expired")
    ) {
      // A directory rebind retires the server's engine. Recover as after a
      // lost connection.
      restartDelay = message.retryAfterMs ?? 0;
      primary.socket.close();
      return;
    }
    ending = true;
    release();
    try {
      if (!await session.end(message)) {
        showEnd("Session ended (" + message.reason + ").");
      }
    } catch {
      document.body.append(
        element(
          "p",
          "Could not verify the replacement build. Your unconfirmed actions are still on this page.",
        ),
      );
    }
  }

  /** Replaces the page with why it ended and how to open it again. */
  function showEnd(why: string) {
    document.body.replaceChildren(element("p", why));
    if (current) {
      action(document.body, "Reconnect", () => {
        location.reload();
        return Promise.resolve();
      });
    } else {
      document.body.append(
        element("p", "Reopen the invitation link to try again."),
      );
    }
  }

  /** Rechecks the pinned deployment after the requested restart interval. */
  async function reconnect() {
    // A restart can end every session on a connection. Retire the whole
    // group before the remaining close notices can start another recovery.
    const previous = primary;
    const attempt = Symbol();
    while (!stopped && !ending) {
      retire();
      const delay = Math.max(backoff.next(), restartDelay ?? 0);
      restartDelay = undefined;
      await server.channels?.refresh(delay);
      if (stopped || ending) return;
      recovering.add(attempt);
      try {
        if (!await moveViews()) await session.boot();
        return;
      } catch (error) {
        // After welcome the new primary has its own close listener.
        if (
          !(error instanceof DeviceHandshakeInterrupted) || primary !== previous
        ) {
          throw error;
        }
      } finally {
        recovering.delete(attempt);
      }
    }
  }

  const { connect, retire } = identityConnections(
    (did) => {
      // Views that move ask for their own rows from the positions they hold.
      const address = movable() ? undefined : firstView(device);
      return device === rootDevice
        ? connectRoot(did, address)
        : connectDevice(server, device, did, end, address);
    },
    () => stopped || ending,
  );

  /** Opens the connection the page follows, and recovers when it closes. */
  async function openPrimary() {
    primary = await connect(
      current ? localSpace(current.address) : principal,
    );
    const { socket } = primary;
    socket.addEventListener("close", () => {
      if (ending || stopped || !current || primary.socket !== socket) return;
      const kept = movable();
      if (kept) kept.interrupted();
      else {
        release();
        document.body.replaceChildren(
          element("p", "Connection interrupted. Reconnecting…"),
        );
      }
      reconnect().catch((error) => {
        // A newer connection decides what the page shows.
        if (primary.socket !== socket || stopped || ending) {
          return report(error);
        }
        release();
        showEnd("Could not reconnect.");
        report(error);
      });
    }, { once: true });
  }

  /**
   * Returns the pattern's frame when its views can move to another connection.
   * A preview of an earlier version ends with the connection that opened it.
   */
  function movable() {
    return pattern && pattern.branch === undefined ? panels?.frame : undefined;
  }

  /**
   * Moves every view of the page to a new connection. The page keeps what it
   * shows and the values that belong to this tab. Returns false when there is
   * no view to move.
   */
  async function moveViews() {
    if (!movable()) return false;
    await openPrimary();
    const next = primary;
    const drawn = movable();
    if (!drawn) {
      next.socket.close();
      return true;
    }
    try {
      // A connection restores its subscriptions in the order of their IDs.
      const views = [pattern!, ...inlinePatterns].sort((a, b) =>
        a.subId - b.subId
      );
      await Promise.all(views.map(async (view) => {
        try {
          await view.reconnect(next);
        } catch (error) {
          if (
            view === pattern || next.socket.readyState !== WebSocket.OPEN
          ) throw error;
          // An embedded view fails alone and offers to open again.
          report(error);
          view.withdraw();
        }
      }));
    } catch (error) {
      // The next attempt has begun when the connection closed again.
      // Otherwise draw the page from the start.
      if (next.socket.readyState === WebSocket.OPEN) {
        report(error);
        release();
        next.socket.close();
      }
      return true;
    }
    drawn.reconnected(next, registerPending()).catch(report);
    return true;
  }

  async function recordFor(
    target: typeof rootDevice,
    verb: Parameters<RecordStatement>[0],
    bytes: Bytes,
  ) {
    const conn = target === device
      ? await connect(target.principal)
      : await connectRoot(target.principal);
    const owned = target !== device;
    try {
      await recordStatement(server, conn, verb, bytes);
    } finally {
      if (owned) conn.socket.close();
    }
  }
  const record: RecordStatement = (verb, bytes) =>
    recordFor(rootDevice, verb, bytes);
  const registerPending = () => registrationStatus(pending.register(record));

  const origin = document.querySelector<HTMLMetaElement>(
    "meta[name=embedding-origin]",
  )?.content;
  const runtime: Runtime = {
    device,
    deployment: server,
    host: current?.embed && origin
      ? {
        origin,
        lifetimeMs: 10_000n,
        prompt: promptRoot,
        record,
      }
      : undefined,
    listen(active) {
      session = active;
      return () => {
        stopped = true;
        release();
        server.channels?.close();
      };
    },
    views: () => 1 + inlinePatterns.size,
    peer: {
      async connect() {
        if (!current) {
          const status = await registerPending();
          if (!status.ready) throw new Error(status.notice);
          if (status.notice) report(new Error(status.notice));
        }
        await openPrimary();
      },
      async subscribeFresh() {
        if (!current) return;
        release();
        // Let Home and personas start at the first screen, independently
        // of how long the worker takes to render it.
        const screen = primary.engine.firstScreen;
        const recording = screen
          ? screen.then(registerPending, registerPending)
          : registerPending();
        const whenAllSettled = async () => {
          await pattern?.whenSettled();
          await Promise.all(
            [...inlinePatterns.values()].map((p) => p.whenSettled()),
          );
        };
        const viewCallbacks = (
          showTitle?: (value: string | undefined) => void,
        ) => ({
          onTitleChange(value: string | undefined) {
            if (!showTitle) return;
            showTitle(value);
            title = value;
            document.title = value || current.address;
          },
          onOpenAddress(address: string, newTab: boolean) {
            const authority = new URL(address).host;
            const base = authority === location.host
              ? new URL(location.href)
              : new URL("https://" + authority);
            const url = rowLocation(base, {
              address,
              embed: current.embed,
            });
            if (newTab) {
              globalThis.open(url, "_blank", "noopener,noreferrer");
            } else location.assign(url);
          },
          onOpenExternalUrl(url: string) {
            openExternalUrl(url, globalThis);
          },
        });

        panels = await displayPanels(
          current,
          device,
          session,
          connect,
          async (root, sub, showTitle, history) => {
            const active = await mountPattern(
              root,
              sub,
              await patternAssets(),
              server,
              device,
              session,
              primary,
              report,
              current.embed || self !== top || !sub.instance ||
                sub.branch !== undefined
                ? undefined
                : async (input, planHash) => {
                  try {
                    await proposeSpaceAct(
                      device,
                      connect,
                      current.address,
                      sub.instance!,
                      planHash,
                      input,
                      server.identity,
                    );
                  } catch (error) {
                    report(error);
                  }
                },
              {
                urlParameters: sub.branch === undefined
                  ? urlParameters
                  : undefined,
                onSubmit: history.preserve,
                onCommit: history.changed,
                onWithdrawn() {
                  // Open the address again, which says why it is refused.
                  release();
                  primary.socket.close();
                },
                ...viewCallbacks(showTitle),
              },
            );
            if (stopped || ending || !root.isConnected) {
              await active?.close();
              return;
            }
            if (!active) return;
            pattern = active;
            activeSettled = whenAllSettled;
            page.commonfabric = {
              ...page.commonfabric,
              viewSettled: whenAllSettled,
            };
            return {
              whenSettled: active.whenSettled,
              async close() {
                if (pattern === active) await closePattern();
              },
            };
          },
          current.embed || self !== top || !signOut ? undefined : {
            signOut,
            async listPersonas() {
              if (!(await recording).ready) return [];
              const conn = rootDevice === device
                ? await connect(rootDevice.principal)
                : await connectRoot(rootDevice.principal);
              const owned = rootDevice !== device;
              try {
                const rootHome = await directoryFor(
                  () => Promise.resolve(conn),
                  rootDevice.principal,
                );
                return await rootHome.personas();
              } finally {
                if (owned) conn.socket.close();
              }
            },
            switchIdentity(nextPrincipal?: string) {
              const targetSpace = nextPrincipal ?? rootDevice.principal;
              sessionStorage.setItem(personaKey, targetSpace);
              if (localSpace(current.address) === principal) {
                location.assign(
                  rowLocation(new URL(location.href), {
                    address: `cf://${location.host}/${targetSpace}/~root`,
                    embed: false,
                  }).href,
                );
              } else {
                location.reload();
              }
              return Promise.resolve();
            },
            async createPersona() {
              const prompted = globalThis.prompt("Persona label");
              if (prompted === null) return;
              const label = prompted.trim();
              const created = await mintPersona(
                server,
                rootDevice,
                promptRoot,
                label,
              );
              const conn = rootDevice === device
                ? await connect(rootDevice.principal)
                : await connectRoot(rootDevice.principal);
              const owned = rootDevice !== device;
              try {
                const rootHome = await directoryFor(
                  () => Promise.resolve(conn),
                  rootDevice.principal,
                );
                await rootHome.recordPersona(created);
              } finally {
                if (owned) conn.socket.close();
              }
              sessionStorage.setItem(personaKey, created.principal);
              location.assign(
                rowLocation(new URL(location.href), {
                  address: created.profileAddress ||
                    `cf://${location.host}/${created.principal}/~root`,
                  embed: false,
                }).href,
              );
            },
          },
          async (root, sub, address, onWithdrawn) => {
            const active = await mountPattern(
              root,
              sub,
              await patternAssets(),
              server,
              device,
              session,
              primary,
              report,
              current.embed || self !== top || !sub.instance
                ? undefined
                : async (input, planHash) => {
                  try {
                    await proposeSpaceAct(
                      device,
                      connect,
                      address,
                      sub.instance!,
                      planHash,
                      input,
                      server.identity,
                    );
                  } catch (error) {
                    report(error);
                  }
                },
              {
                ...viewCallbacks(),
                onWithdrawn() {
                  if (active) inlinePatterns.delete(active);
                  onWithdrawn();
                },
              },
            );
            if (stopped || ending || !root.isConnected) {
              await active?.close();
              return undefined;
            }
            if (!active) return undefined;
            inlinePatterns.add(active);
            return async () => {
              inlinePatterns.delete(active);
              await active.close();
            };
          },
          recording,
        );
      },
      async queryOutcome(event) {
        const connection = await connect(
          didFromDigest(Uint8Array.fromHex(event.space)),
        );
        return connection.driver.queryOutcome(event);
      },
      report,
      send(bytes) {
        return sendRowAction(bytes, pattern, primary.driver, inlinePatterns);
      },
      discard() {
        release();
        document.body.replaceChildren();
      },
      replace(build) {
        const resume = current
          ? location.href
          : rowLocation(new URL(location.href), {
            address: `cf://${location.host}/${principal}/~root`,
            embed: false,
          }).href;
        history.replaceState(
          {
            ...history.state,
            cfUpdate: build.manifest.identifier,
          },
          "",
          resume,
        );
        location.reload();
      },
    },
    display(state) {
      if (state.address !== current?.address) location.reload();
      else document.title = title || state.address;
    },
  };
  return { runtime, connect, principal };
}

/** Preserves a pending-action dialog on a refused handshake. */
function report(error: unknown) {
  document.body.append(
    element("p", error instanceof Error ? error.message : "Shell unavailable"),
  );
}

/**
 * Opens invitations lazily so the fragment is gone before any network
 * request. The page's entry consumes a device link before it calls this. An
 * earlier build that loads this one passes no link, since it consumed the
 * fragment itself.
 */
export async function startRowShell(
  initialUrl = location.href,
  assets?: PatternAssets,
  initialDeviceLink: DeviceLinkFragment = { kind: "absent" },
  initialDescription?:
    | SignedDescription
    | Promise<SignedDescription | undefined>,
) {
  // The HTML bootstrap captures the URL before importing this module.
  if (looksLikeDeviceLink(new URL(initialUrl).hash)) initialUrl = location.href;
  installTheme();
  const login = deviceLogin(initialDeviceLink, report);
  let joining: ReturnType<typeof browserRuntime> | undefined;
  const invitations = invitationClient(location.host, () => {
    joining ??= deployment().then((server) => browserRuntime(server, login))
      .then(async (app) => {
        await startSession(app.runtime);
        return app;
      });
    return joining;
  }, (address) => {
    location.replace(rowLocation(new URL(location.href), {
      address,
      embed: false,
    }));
  });
  try {
    if (history.state?.cfUpdate && !location.pathname.startsWith("/join")) {
      const build = await newestBuild(
        new URL(location.origin),
        deploymentPin(),
        fetch,
        "startup",
      );
      history.replaceState({ cfTab: history.state.cfTab }, "");
      login.dispose();
      const next = await importMainModule(build, import.meta.url);
      const start = next ? next.startRowShell : startRowShell;
      if (typeof start === "function") {
        // This build consumed the device link before it loaded the next.
        await start(
          initialUrl,
          buildAssets(build),
          { kind: "absent" },
          build.signedDescription,
        );
      }
      return;
    }
    return await bootRowShell(invitations, async () => {
      const server = await deployment(await initialDescription);
      const personal = ["/", "/index.html"].includes(
        location.pathname,
      );
      const state = personal
        ? "personal"
        : readLocation(new URL(location.href));
      if (state !== "personal") showRowPath(state);
      if (state !== "personal" && state.embed) await embeddingBuild(server);
      const app = await browserRuntime(server, login, state, assets);
      return app.runtime;
    }, initialUrl);
  } catch (error) {
    login.discardPending();
    report(error);
  }
}
