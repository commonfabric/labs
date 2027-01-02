/** Browser entry for canonical row addresses and fragment-only invitations. */

import {
  AnotherVersionNeeded,
  asksForUpdate,
  Backoff,
  browserDeployment,
  claimUpdate,
  connectDevice,
  type Deployment,
  describeSettled,
  type DeviceConnection,
  DeviceHandshakeInterrupted,
  didFromDigest,
  DirectoryBusy,
  type EarlyStart,
  ensurePersonalRoot,
  invokeSettled,
  lookupSettled,
  mintPersona,
  mountPattern,
  type PatternAssets,
  type RecordStatement,
  RowDisconnected,
  type RowSession,
  ServerUnavailable,
  spaceDigest,
  type UnconfirmedAction,
  unsavedTexts,
  verifiedBuild,
  whenAvailable,
} from "@commonfabric/lib-shell/row";
import {
  newestBuild,
  type SignedDescription,
  type ViewSubscription,
} from "@commonfabric/client";
import {
  formatAddress,
  parseAddressStrict,
} from "@commonfabric/client/address";
import { binaryRecords, holdsWrites } from "@commonfabric/client/host";
import {
  type Bytes,
  decodeClientMessage,
  type EndSession,
  invitesBack,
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
import { holdNavigation } from "./hold-navigation.ts";
import { hasPendingInvitation } from "./join-link.ts";
import { joinRowSpace } from "./leave.ts";
import {
  isPersonal,
  openExternalUrl,
  pageParameters,
  readLocation,
  rowLocation,
} from "./location.ts";
import { committed, previewInvitation, reviewRows } from "./members.ts";
import { directoryPeople } from "./directory.ts";
import { membershipTarget, rootTitle } from "./membership.ts";
import { showMessage } from "./messages.ts";
import {
  directoryFor,
  displayPanels,
  localSpace,
  type Panels,
  registrationStatus,
} from "./panels.ts";
import { deviceLogin, promptRoot } from "./sign-in.ts";
import { openWithNotice, unavailableNotice } from "./busy.ts";
import { proposeSpaceAct } from "./space-act.ts";
import { installTheme } from "./theme.ts";
import {
  bootRowShell,
  choosesToForget,
  type Runtime,
  showUnsaved,
  startSession,
  unsavedShown,
} from "./update-controller.ts";
import { askBeforeLeaving, findObstacle, showWaiting } from "./waiting.ts";

// Embedding applications can serve the same verified inventory independently.
export { embeddingBuild };

/** How long a page that the person has come back to connects without a word. */
const COME_BACK_NOTICE_MS = 1_000;

type ActionView = Pick<
  NonNullable<Awaited<ReturnType<typeof mountPattern>>>,
  "send"
>;

/**
 * Sends actions from the page and its parts through their shared view. Once
 * the page has `ended`, also because another of its sessions ended, it sends
 * none, and they wait for the next page.
 */
export function sendRowAction(
  bytes: Bytes,
  pattern: ActionView | undefined,
  connection: {
    socket: { readyState: number };
    driver: Pick<DeviceConnection["driver"], "invoke">;
  } | undefined,
  ended: boolean,
) {
  // A view that closes hands over its unsent actions. They wait for the next
  // connection.
  if (ended || connection?.socket.readyState !== WebSocket.OPEN) return false;
  const event = decodeClientMessage(bytes);
  if (event.kind !== "event") throw new Error("Expected a journaled action");
  return pattern ? pattern.send(bytes) : connection.driver.invoke(event);
}

/** Hides all that the document shows, and keeps its layout. */
function hide(hidden: boolean) {
  const { style } = document.documentElement;
  style.visibility = hidden ? "hidden" : "";
  // An element inside can be visible in a hidden one.
  style.opacity = hidden ? "0" : "";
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

/**
 * Sends the delegation that the record at `key` holds, then clears that record.
 * A second record notes that a page has begun to send it, so `send` learns
 * whether an earlier page may already have stored it. Returns whether the
 * records could not be cleared.
 */
export async function sendPending(
  records: Pick<ReturnType<typeof binaryRecords>, "update">,
  key: string,
  statement: Uint8Array,
  send: (bytes: Bytes, repeated: boolean) => Promise<void>,
) {
  const sentKey = key + ".sent";
  const matches = (stored: unknown) =>
    stored instanceof Uint8Array && sameStatement(stored, statement);
  let repeated = false;
  try {
    await records.update(sentKey, (sent) => {
      repeated = matches(sent);
      return statement;
    });
  } catch {
    // Without the note, a later page only sends the delegation again.
  }
  await send(statement.slice(), repeated);
  try {
    for (const each of [key, sentKey]) {
      await records.update(
        each,
        (current) => matches(current) ? undefined : current,
      );
    }
  } catch {
    return true;
  }
  return false;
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

/** Whether Home lists the same delegation and has not revoked it. */
async function homeHolds(
  driver: DeviceConnection["driver"],
  instance: string,
  delegation: Bytes,
) {
  const api = await describeSettled(driver, instance);
  for await (const { fields } of reviewRows(driver, api, instance, 14)) {
    if (
      matchesDelegation(delegation, fields.get(3)?.value, fields.get(4)?.value)
    ) return true;
  }
  return false;
}

/**
 * Stores a delegation or its revocation in Home, waiting while Home is moving
 * or waking. Returns also if Home already holds the same delegation. With
 * `repeated`, which says that an earlier page sent the delegation and may have
 * lost the answer, it looks for the delegation in Home before it sends it.
 */
export async function storeStatement(
  driver: DeviceConnection["driver"],
  instance: string,
  verb: Parameters<RecordStatement>[0],
  bytes: Bytes,
  repeated = false,
) {
  if (repeated && await homeHolds(driver, instance, bytes)) return;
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
  // Another page can store the delegation first. The guard only confirms that
  // the ID is taken, so check what Home actually stored.
  if (
    verb === "record-delegation" && outcome.kind === "rejected" &&
    outcome.reason.class === "guard" &&
    await homeHolds(driver, instance, bytes)
  ) return;
  committed(outcome);
}

/** Pins a same-origin deployment before sending a device proof. */
async function deployment(
  initial?: SignedDescription,
  sockets?: EarlyStart["sockets"],
): Promise<Deployment> {
  const server = await browserDeployment(
    new URL(location.origin),
    deploymentPin(),
    initial,
    sockets,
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

/** Returns the space that a page's URL names. The personal page names none. */
export function openingSpace(url: URL) {
  try {
    return isPersonal(url) ? undefined : localSpace(readLocation(url).address);
  } catch {
    // The page reports an invalid address when it opens it.
    return undefined;
  }
}

type SendProposal = (
  address: string,
  instance: string,
  planHash: string,
  input: Readonly<Record<string, unknown>>,
) => Promise<void>;

/** A proposal must resolve to the instance of the subscription that showed it. */
export function spaceActFor(
  address: string,
  page: Pick<ViewSubscription, "instance" | "branch">,
  send: SendProposal,
  onError: (error: unknown) => void,
) {
  if (!page.instance || page.branch !== undefined) return;
  return async (
    input: Readonly<Record<string, unknown>>,
    planHash: string,
    view: Pick<ViewSubscription, "subId" | "space" | "instance" | "branch">,
    pageSubId: number,
  ) => {
    if (!view.instance || view.branch !== undefined) return;
    try {
      const origin = view.subId === pageSubId ? address : formatAddress({
        authority: parseAddressStrict(address).authority,
        space: didFromDigest(Uint8Array.fromHex(view.space)),
        entity: { kind: "row", id: Uint8Array.fromHex(view.instance) },
        tokens: [],
      });
      await send(origin, view.instance, planHash, input);
    } catch (error) {
      onError(error);
    }
  };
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

/** The notice that stands in place of the page while it has no connection. */
function interruption() {
  return document.querySelector("body > .row-interruption");
}

/** Replaces the page with the notice that it has no connection. */
function showInterruption(error?: unknown) {
  const message = error instanceof ServerUnavailable
    ? unavailableNotice
    : "Reconnecting…";
  const notice = element("p", "Connection interrupted. " + message);
  notice.className = "row-interruption";
  document.body.replaceChildren(notice);
}

/**
 * Returns whether the server went away, or was unavailable, before it accepted
 * a session. The next wait of `backoff` then lasts as long as the server asked.
 */
function isInterruption(error: unknown, backoff: Backoff) {
  if (error instanceof ServerUnavailable) backoff.postpone(error.retryAfterMs);
  return error instanceof ServerUnavailable ||
    error instanceof DeviceHandshakeInterrupted;
}

/**
 * Handles terminal messages from every socket through the tab's one journal.
 * Throws `DeviceHandshakeInterrupted`, `ServerUnavailable` or
 * `RowDisconnected` when the server goes away before a page that has a `route`
 * has a session.
 */
async function browserRuntime(
  server: Deployment,
  login: ReturnType<typeof deviceLogin>,
  route?: ReturnType<typeof readLocation> | "personal",
  assets?: PatternAssets,
  backoff = new Backoff(),
) {
  const page: typeof globalThis & { commonfabric?: Record<string, unknown> } =
    globalThis;
  let session: RowSession;
  let primary: DeviceConnection;
  // The connection on which the server refused the page's view for a reason
  // that the page does not know.
  let refusedOn: DeviceConnection | undefined;
  let title: string | undefined;
  let pattern: Awaited<ReturnType<typeof mountPattern>>;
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
  // Whether the page has had content since it was last opened from the start.
  let shown = false;
  // The number of times that the page has lost its connection.
  let interruptions = 0;
  // The connection that the page closed when the person left it, until it has
  // another one.
  let rested: WebSocket | undefined;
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
  const personaKey = "cf.row.persona." + server.identity;
  const requestedPersona = sessionStorage.getItem(personaKey);
  // The root session can be needed to select a separate persona.
  const firstView = (active: { principal: string }) =>
    openingAddress(route, active.principal);
  const { device: rootDevice, connection: enrolled } = await login.authenticate(
    server,
    async (_verb, bytes) => {
      await statements.write(statementKey, bytes);
    },
    end,
    requestedPersona ? undefined : firstView,
  );
  const wanted = () => !stopped && !ending;
  /** Opens a session for a person who waits for it. */
  const opened = <T>(open: () => Promise<T>) =>
    openWithNotice(server, open, wanted);
  /**
   * Opens a session. A page without a route waits here for an unavailable
   * server. Any other page reconnects, as after a lost connection.
   */
  const open = (
    as: typeof rootDevice,
    did: string,
    address?: string,
  ): Promise<DeviceConnection> => {
    const connect = () => connectDevice(server, as, did, end, address);
    return route ? connect() : opened(connect);
  };
  let initial = enrolled;
  const connectRoot = (did: string, address?: string) => {
    const linked = initial;
    initial = undefined;
    return linked?.socket.readyState === WebSocket.OPEN
      ? Promise.resolve(linked)
      : open(rootDevice, did, address);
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
        } catch {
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
      }
    } finally {
      conn?.socket.close();
    }
  }
  const principal = device.principal;
  const current = route === "personal"
    ? {
      address: `cf://${location.host}/${principal}/~root`,
      embed: false,
    }
    : route;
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
  /** Handles the end of the session that `socket` carried. */
  async function end(message: EndSession, socket: WebSocket) {
    if (ending || stopped) return;
    if (
      route && message.kind === "closing" &&
      (message.reason === "restart" || message.reason === "expired" ||
        invitesBack(message))
    ) {
      // A directory rebind retires the server's engine. Recover as after a
      // lost connection. The session can end before `primary` is set.
      backoff.postpone(message.retryAfterMs);
      primary?.socket.close();
      throw new DeviceHandshakeInterrupted("Session interrupted");
    }
    if (!session) {
      // Initial enrollment can require an update before a principal or
      // journal has been selected. No pending actions have been opened yet.
      if (asksForUpdate(message)) {
        const build = await verifiedBuild(server, "startup");
        claimUpdate(build);
        history.replaceState({
          cfTab: history.state?.cfTab ?? crypto.randomUUID(),
          cfUpdate: build.manifest.identifier,
        }, "");
        location.reload();
      }
      return;
    }
    ending = true;
    const entered = pattern?.gesturesEntered();
    if (entered) {
      await entered;
      if (stopped) return;
    }
    release();
    try {
      if (!await session.end(message, claimUpdate)) {
        showEnd(
          "Session ended (" + message.reason + ").",
          message.reason === "protocol" && socket === primary?.socket
            ? session.unread
            : [],
        );
      }
    } catch (error) {
      if (error instanceof AnotherVersionNeeded) reloadNewest();
      showEnd(
        (error instanceof AnotherVersionNeeded
          ? error.message
          : "Could not verify the replacement build.") +
          " Your unconfirmed actions are still on this page.",
      );
    }
  }

  /** Loads the page again. The next page sends the actions that still wait. */
  async function reopen() {
    if (!current || !session?.pending.length || !await session.reload()) {
      location.reload();
    }
  }

  /**
   * Replaces the page with why it ended and how to open it again. If the server
   * could not read a message, `suspects` are the waiting actions that can be
   * the cause. The person can then go on without them.
   */
  function showEnd(why: string, suspects: readonly UnconfirmedAction[] = []) {
    document.body.replaceChildren(element("p", why));
    // The tab keeps an open invitation, so a join page shows it again.
    if (current || hasPendingInvitation()) {
      action(document.body, "Reconnect", reopen);
      if (current && suspects.length) {
        action(document.body, "Reconnect without these changes", async () => {
          if (!await choosesToForget(suspects)) return;
          await session.forget(new Set(suspects.map((a) => a.clientEventId)));
          await reopen();
        });
      }
    } else {
      document.body.append(
        element("p", "Reopen the invitation link to try again."),
      );
    }
  }

  /**
   * Says that the page has lost its connection, and opens it on another. A page
   * that the person has come back to connects at once, and says so only if that
   * takes long.
   */
  function recover(error?: unknown, back = false) {
    const previous = primary;
    const turn = ++interruptions;
    session.disconnected();
    const kept = movable();
    if (!kept) {
      release();
      showInterruption(error);
    } else if (back) {
      setTimeout(() => {
        if (turn === interruptions && primary === previous) {
          movable()?.interrupted();
        }
      }, COME_BACK_NOTICE_MS);
    } else kept.interrupted();
    reconnect(back).catch((error) => {
      // The new connection was lost as well, and that recovery goes on.
      if (turn !== interruptions) return;
      interruption()?.remove();
      // A newer connection decides what the page shows.
      if (primary !== previous || stopped || ending) return report(error);
      release();
      showEnd("Could not reconnect.");
      report(error);
    });
  }

  /** Records that the page has content, and shows it. */
  function showContent() {
    shown = true;
    interruption()?.remove();
  }

  /**
   * Closes the connections of a page that the person leaves and the browser
   * keeps. A page with a waiting action or text closes instead: that sends what
   * it can, and leaves the text to the next page. So does a page that shows no
   * view that can move to another connection.
   */
  function rest() {
    if (
      !movable() || current?.embed || self !== top || stopped || ending ||
      !isConnected() ||
      pattern!.unentered.length || session.pending.length ||
      holdsWrites(primary.socket) || primary.driver.holdsWrites ||
      unsavedShown()
    ) return false;
    if (!pattern!.keepTexts()) return false;
    if (unsavedTexts(server.identity, device.principal)?.waiting) return false;
    hide(true);
    rested = primary.socket;
    retire();
    server.channels?.disconnect();
    return true;
  }

  /**
   * Shows the page again. The person can have signed out meanwhile, or chosen
   * another persona, and a value can have expired. The page stays hidden until
   * it has checked that.
   */
  async function comeBack() {
    const persona = sessionStorage.getItem(personaKey) ?? rootDevice.principal;
    if (
      persona !== principal || !await login.holds(server, rootDevice) ||
      !await pattern?.catchUp()
    ) return location.reload();
    hide(false);
    recover(undefined, true);
  }

  /**
   * Rechecks the pinned deployment after the requested restart interval, or at
   * once for a person who has come `back`.
   */
  async function reconnect(back = false) {
    // A restart can end every session on a connection. Retire the whole
    // group before the remaining close notices can start another recovery.
    const previous = primary;
    let opened = shown;
    while (!stopped && !ending) {
      retire();
      await server.channels?.refresh(back ? 0 : backoff.next(opened));
      back = false;
      opened = false;
      if (stopped || ending) return;
      try {
        if (!await moveViews()) await session.boot();
        return;
      } catch (error) {
        // After welcome the new primary has its own close listener.
        if (primary !== previous || !isInterruption(error, backoff)) {
          throw error;
        }
        if (!primary && !stopped && !ending) showInterruption(error);
      }
    }
  }

  const { connect, retire } = identityConnections(
    (did) => {
      // Views that move ask for their own rows from the positions they hold.
      const address = movable() ? undefined : firstView(device);
      return device === rootDevice
        ? connectRoot(did, address)
        : open(device, did, address);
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
      if (
        ending || stopped || !current || primary.socket !== socket ||
        rested === socket
      ) return;
      recover();
    }, { once: true });
  }

  /**
   * Returns the pattern's frame when the page can move to another connection.
   * A preview of an earlier version ends with the connection that opened it.
   */
  function movable() {
    return pattern && pattern.branch === undefined ? panels?.frame : undefined;
  }

  /**
   * Moves the page and its parts to a new connection. The page keeps what it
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
      await pattern!.reconnect(next);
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
    repeated = false,
  ) {
    const conn = target === device
      ? await connect(target.principal)
      : await whenAvailable(() => connectRoot(target.principal), wanted);
    const owned = target !== device;
    try {
      const { driver } = conn;
      const [instance] = await Promise.all([
        lookupSettled(() => driver.spaceInstance()),
        verb === "record-delegation"
          ? ensurePersonalRoot(server, conn)
          : undefined,
      ]);
      await storeStatement(driver, instance, verb, bytes, repeated);
    } finally {
      if (owned) conn.socket.close();
    }
  }
  const record: RecordStatement = (verb, bytes) =>
    recordFor(rootDevice, verb, bytes);
  const registerPending = () =>
    registrationStatus(
      statements.read(statementKey).then(register),
      () => primary,
    );

  /** Persists a pending grant and prepares Home for the sidebar. */
  async function register(statement: unknown) {
    return statement instanceof Uint8Array &&
      await sendPending(
        statements,
        statementKey,
        statement,
        (bytes, repeated) =>
          recordFor(rootDevice, "record-delegation", bytes, repeated),
      );
  }

  let spaceNames: Promise<Map<string, string>> | undefined;

  /** Reads the names in the person's list of spaces. */
  async function readSpaceNames() {
    const names = new Map<string, string>();
    try {
      const personal = await directoryFor(connect, principal);
      for (const space of await personal.spaces()) {
        names.set(space.did, space.name.trim());
      }
    } catch {
      // The list is a help only. The change waits also without a name.
    }
    // The next question reads the list again.
    if (!names.size) spaceNames = undefined;
    return names;
  }

  /** Names a space by the title of its page, or by its last characters. */
  function shortSpaceName(did: string) {
    const here = current && localSpace(current.address) === did;
    return here && title || "Space · " + did.slice(-6);
  }

  const isConnected = () => primary?.socket.readyState === WebSocket.OPEN;

  /** What the changes to a space wait for, or nothing without a connection. */
  async function obstacle(space: string) {
    if (!isConnected()) return;
    const { driver, socket } = primary;
    try {
      return await findObstacle(
        didFromDigest(Uint8Array.fromHex(space)),
        principal,
        {
          async name(did) {
            spaceNames ??= readSpaceNames();
            return (await spaceNames).get(did);
          },
          shortName: shortSpaceName,
          async closed(did) {
            const address = `cf://${location.host}/${did}/~space`;
            try {
              return (await driver.resolve(address)).kind === "unavailable";
            } catch (error) {
              // A server without capacity says nothing about the space.
              if (error instanceof DirectoryBusy) return false;
              throw error;
            }
          },
        },
      );
    } catch (error) {
      // The notice asks again on the next connection.
      if (socket.readyState === WebSocket.OPEN) throw error;
    }
  }

  const origin = document.querySelector<HTMLMetaElement>(
    "meta[name=embedding-origin]",
  )?.content;
  const runtime: Runtime = {
    location: current,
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
      const status = element("p", "");
      status.setAttribute("role", "status");
      const say = (text: string) => {
        status.textContent = text;
        (document.querySelector(".row-shell") ?? document.body).append(status);
      };
      const keep = (leaving = false) => {
        const saved = !unsavedShown();
        const kept = pattern?.keepTexts(leaving && saved) ?? true;
        return saved && kept;
      };
      const stopHolding = holdNavigation({
        saved() {
          return pattern?.textSaved();
        },
        keep,
        unsent: () =>
          unsavedShown() ||
          !!unsavedTexts(server.identity, device.principal)?.waiting,
        waiting() {
          say("Saving what you typed… Press again to leave now.");
          return () => status.remove();
        },
        stays: () =>
          say(
            "Some of what you typed was not saved. This page shows it, so that you can copy it before you leave.",
          ),
      });
      // A browser can end a hidden page without another event.
      const keepNow = () => void keep();
      document.addEventListener("visibilitychange", keepNow);
      const stopWaiting = showWaiting(
        session,
        obstacle,
        () => document.querySelector(".row-shell") ?? document.body,
        report,
      );
      const stopAsking = askBeforeLeaving(
        session,
        () =>
          isConnected() && !holdsWrites(primary.socket) &&
          !primary.driver.holdsWrites,
      );
      return () => {
        stopped = true;
        stopWaiting();
        stopAsking();
        stopHolding();
        document.removeEventListener("visibilitychange", keepNow);
        release();
        server.channels?.close();
      };
    },
    recovers(error) {
      if (!current || stopped || ending) return false;
      // Without a first connection there is no close event to follow.
      if (!primary && isInterruption(error, backoff)) recover(error);
      return interruptions > 0;
    },
    subscriptions: () => pattern?.subscriptions ?? 1,
    rest,
    comeBack() {
      if (!rested || primary.socket !== rested) return false;
      comeBack().catch(() => location.reload());
      return true;
    },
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
        shown = false;
        const turn = interruptions;
        const notice = interruption();
        // Let Home and personas start at the first screen, independently
        // of how long the worker takes to render it.
        const screen = primary.engine.firstScreen;
        const recording = screen
          ? screen.then(registerPending, registerPending)
          : registerPending();
        const propose: SendProposal = (address, instance, plan, input) =>
          proposeSpaceAct(
            device,
            connect,
            address,
            instance,
            plan,
            input,
            server.identity,
          );

        const opening = displayPanels(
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
              current.embed || self !== top
                ? undefined
                : spaceActFor(current.address, sub, propose, report),
              {
                urlParameters: sub.branch === undefined
                  ? urlParameters
                  : undefined,
                people: directoryPeople(
                  principal,
                  () => directoryFor(connect, principal),
                  async (did) => {
                    spaceNames ??= readSpaceNames();
                    const name = (await spaceNames).get(did);
                    if (name) return name;
                    return await rootTitle((await connect(did)).driver, did);
                  },
                  () => {
                    spaceNames = undefined;
                  },
                ),
                onUnsavedText: showUnsaved,
                onSubmit: history.preserve,
                onCommit: history.changed,
                onWithdrawn(code) {
                  if (code === "unknown") {
                    // The next session opens the address again.
                    panels?.frame?.withdrawn().catch(report);
                    refusedOn = primary;
                    closePattern()?.catch(report);
                    return;
                  }
                  // Open the address again, which says why it is refused.
                  release();
                  primary.socket.close();
                },
                onTitleChange(value: string | undefined) {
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
              },
            );
            if (stopped || ending || !root.isConnected) {
              await active?.close();
              return;
            }
            if (!active) return;
            pattern = active;
            showContent();
            activeSettled = active.whenSettled;
            page.commonfabric = {
              ...page.commonfabric,
              viewSettled: active.whenSettled,
            };
            return {
              whenSettled: active.whenSettled,
              async close() {
                if (pattern === active) await active.leave();
                if (pattern === active) await closePattern();
              },
            };
          },
          current.embed || self !== top ? undefined : {
            async listPersonas() {
              if (!(await recording).ready) return [];
              const conn = rootDevice === device
                ? await connect(rootDevice.principal)
                : await whenAvailable(
                  () => connectRoot(rootDevice.principal),
                  wanted,
                );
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
              if (nextPrincipal && nextPrincipal !== rootDevice.principal) {
                sessionStorage.setItem(personaKey, nextPrincipal);
              } else {
                sessionStorage.removeItem(personaKey);
              }
              const targetSpace = nextPrincipal ?? rootDevice.principal;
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
                opened,
              );
              const conn = await opened(() =>
                rootDevice === device
                  ? connect(rootDevice.principal)
                  : connectRoot(rootDevice.principal)
              );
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
          recording,
        );
        // The page stays hidden behind the notice until it has content, so
        // that attempts which fail do not make it flash.
        if (notice) document.body.append(notice);
        const drawn = await opening;
        if (turn !== interruptions) {
          drawn?.close().catch(report);
          throw new RowDisconnected("Connection interrupted");
        }
        panels = drawn;
        showContent();
      },
      async queryOutcome(event) {
        const connection = await connect(
          didFromDigest(Uint8Array.fromHex(event.space)),
        );
        return connection.driver.askOutcome(event);
      },
      report,
      send(bytes) {
        // The driver can send only calls of exported functions. An action of
        // the refused view waits for the next view.
        if (!pattern && refusedOn === primary) return false;
        return sendRowAction(bytes, pattern, primary, ending);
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

/**
 * Makes the next reload of this history entry load the newest build, as an
 * update does. The page that a server returns can be of an older one (CONN-25).
 */
function reloadNewest() {
  history.replaceState({ ...history.state, cfUpdate: true }, "");
}

/** Preserves a pending-action dialog on a refused handshake. */
function report(error: unknown) {
  showMessage(error instanceof Error ? error.message : "Shell unavailable");
}

/**
 * Opens invitations lazily so the fragment is gone before any network
 * request. The page's entry consumes a device link before it calls this. An
 * earlier build that loads this one passes no link, since it consumed the
 * fragment itself. `sockets` can hold a connection that the page prepared.
 */
export async function startRowShell(
  initialUrl = location.href,
  assets?: PatternAssets,
  initialDeviceLink: DeviceLinkFragment = { kind: "absent" },
  initialDescription?:
    | SignedDescription
    | Promise<SignedDescription | undefined>,
  sockets?: EarlyStart["sockets"],
) {
  // The HTML bootstrap captures the URL before importing this module.
  if (looksLikeDeviceLink(new URL(initialUrl).hash)) initialUrl = location.href;
  installTheme();
  const login = deviceLogin(initialDeviceLink, report);
  let joining: ReturnType<typeof browserRuntime> | undefined;
  let previewedInstance: string | undefined;
  async function invitation(address: string) {
    const did = localSpace(address);

    const starting = joining ??= deployment().then((server) =>
      browserRuntime(server, login)
    ).then(
      async (app) => {
        await startSession(app.runtime);
        return app;
      },
    );
    let app;
    try {
      app = await starting;
    } catch (error) {
      // The person can try again, which needs a session of its own.
      if (joining === starting) joining = undefined;
      throw error;
    }
    const remote = await app.connect(did);
    return { ...app, did, remote };
  }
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
    return await bootRowShell({
      async preview(
        { address, instance: route, arguments: { secret, invitationId } },
      ) {
        const { remote } = await invitation(address);
        const terms = await previewInvitation(
          remote,
          route,
          invitationId,
          secret,
        );
        previewedInstance = terms.instance;
        return terms;
      },
      async join(
        { address, instance: route, arguments: { secret, invitationId } },
      ) {
        const { connect, principal, did, remote } = await invitation(address);
        const personal = await directoryFor(connect, principal);
        // A spent invitation cannot be previewed again after a lost receipt.
        const open = async (instance?: string) => {
          const id = instance ??
            (await previewInvitation(remote, route, invitationId, secret))
              .instance;
          return membershipTarget(
            remote.driver,
            principal,
            location.host,
            did,
            id,
          );
        };
        await joinRowSpace(
          { did, instance: route ?? previewedInstance, open },
          personal,
          invitationId,
          secret,
        );
        location.replace(rowLocation(new URL(location.href), {
          address: address.replace(/~space$/, "~root"),
          embed: false,
        }));
      },
    }, async () => {
      const server = await deployment(await initialDescription, sockets);
      const url = new URL(location.href);
      const state = isPersonal(url) ? "personal" : readLocation(url);
      if (state !== "personal" && state.embed) await embeddingBuild(server);
      const backoff = new Backoff();
      while (true) {
        try {
          const app = await browserRuntime(
            server,
            login,
            state,
            assets,
            backoff,
          );
          return app.runtime;
        } catch (error) {
          if (
            !(isInterruption(error, backoff) ||
              error instanceof RowDisconnected)
          ) {
            interruption()?.remove();
            throw error;
          }
          showInterruption(error);
          await server.channels?.refresh(backoff.next(false));
        }
      }
    }, initialUrl);
  } catch (error) {
    login.discardPending();
    assets?.startedWorker?.()?.close();
    report(error);
    // The page ended before it had a session, and so without waiting actions.
    if (error instanceof AnotherVersionNeeded) {
      reloadNewest();
      action(document.body, "Reconnect", () => {
        location.reload();
        return Promise.resolve();
      });
    }
  }
}
