/** A device-authenticated directory socket with out-of-band update handling. */

import {
  type Bytes,
  decodeControl,
  decodeRows,
  encodeControl,
  encodeSpaceMessage,
  type EndSession,
  FrameWriter,
  invitesBack,
  type ResultValue,
  spaceArguments,
  type SpaceRequest,
  spaceVerbs,
  type Welcome,
} from "@commonfabric/client/protocol";

import { browserSupport } from "../../../client/src/boot/manifest.ts";
import { ServerUnavailable } from "../../../client/src/driver/connection.ts";
import { EngineSession } from "../../../client/src/driver/engine.ts";
import { arrivedAt } from "../../../client/src/host/session-sockets.ts";
import {
  directorySocket,
  type RootSource,
} from "../../../client/src/host/transport.ts";
import {
  encodeDelegation,
  fullScope,
  issueDelegation,
  SigningKey,
} from "../../../client/src/identity/mod.ts";
import { pageFeatures } from "../../../client/src/trusted/interaction.ts";
import {
  type DeviceIdentity,
  didFromDigest,
  DirectoryBusy,
  newSpace,
  type RootPrompt,
  RowDriver,
  signGenesis,
  spaceDigest,
} from "./device-identity.ts";
import { type Deployment, deviceChannel } from "./reload.ts";
import {
  describeSettled,
  invokeSettled,
  lookupSettled,
  resolveSettled,
  SETTLE_BUDGET_MS,
} from "./settle.ts";

/** The transport closed before the server accepted or refused the device. */
export class DeviceHandshakeInterrupted extends Error {}

/**
 * Starts control handling before the first challenge and keeps it through
 * renewal. `end` receives what ended the session, except a refusal because the
 * server is unavailable, which rejects with `ServerUnavailable`.
 */
export async function connectDevice(
  deployment: Deployment,
  device: DeviceIdentity,
  did: string,
  end: (message: EndSession, socket: WebSocket) => Promise<void>,
  firstView?: string,
) {
  const { identity, base } = deployment;
  // The read runs while the connection opens, and `open` does not wait for it.
  const space = spaceDigest(did);
  const kept = device.keptPlans(space);
  let heldPlans: Bytes[] = [];
  const cannotRemove = (error: unknown) =>
    console.warn("Cannot remove the kept plans", error);
  const forgetPlans = (of: string) => {
    const plans = of === space ? kept : device.keptPlans(of);
    plans?.forgetSpace().catch(cannotRemove);
  };
  const { socket, homeRoot, profileRoot, defaultRoots } = await deviceChannel(
    deployment,
  );
  socket.binaryType = "arraybuffer";
  const ready = Promise.withResolvers<Welcome>();
  function finish(message: EndSession) {
    ending = true;
    socket.close();
    return end(message, socket);
  }
  let proof: Awaited<ReturnType<DeviceIdentity["open"]>> | undefined;
  let challenged = false;
  let active = false;
  let ending = false;
  let renewal: ReturnType<typeof setTimeout> | undefined;
  let started = 0;
  let serverTime = 0n;
  let expires = 0n;
  socket.addEventListener("close", () => {
    clearTimeout(renewal);
    if (!ending) {
      ready.reject(new DeviceHandshakeInterrupted("Connection closed"));
    }
  }, { once: true });
  function fail(error: unknown) {
    ready.reject(error);
    socket.close();
  }
  socket.addEventListener("message", (event) => {
    try {
      const bytes = new Uint8Array(event.data);
      if (active && (bytes[5] < 13 || bytes[5] > 19)) return;
      event.stopImmediatePropagation();
      const message = decodeControl(bytes);
      if (message.kind === "closing" || message.kind === "refused") {
        if (
          message.kind === "refused" &&
          (message.reason === "unavailable" || invitesBack(message))
        ) {
          ready.reject(new ServerUnavailable(message.retryAfterMs));
          socket.close();
          return;
        }
        if (
          message.reason === "authority" || message.reason === "authentication"
        ) {
          kept?.forget().catch(cannotRemove);
        }
        finish(message).then(
          () =>
            ready.reject(new Error("Session ended (" + message.reason + ")")),
          ready.reject,
        );
        return;
      }
      if (message.kind === "challenge" && !challenged) {
        challenged = true;
        if (!message.offers.includes("first-view")) firstView = undefined;
        if (kept && message.offers.includes("held-plans")) {
          heldPlans = kept.hashes();
        }
        serverTime = message.time;
        started = arrivedAt(socket);
        device.open(
          base,
          identity,
          message,
          browserSupport,
          [
            ...pageFeatures,
            "first-drawing",
            ...(firstView ? ["first-view" as const] : []),
            ...(heldPlans.length ? ["held-plans" as const] : []),
          ],
          homeRoot,
          started,
        ).then((made) => {
          if (socket.readyState !== WebSocket.OPEN) return;
          proof = made;
          const { message: open } = made;
          socket.send(
            encodeControl(
              open.clientKind === "engine"
                ? { ...open, firstView, heldPlans }
                : open,
            ),
          );
        }).catch(fail);
        return;
      }
      if (message.kind === "welcome" && proof && !active) {
        proof.accept(message, socket);
        active = true;
      } else if (!active || message.kind !== "renewed") {
        throw new Error("Unexpected session message");
      }
      const remaining = Number(message.expires - serverTime) -
        (performance.now() - started);
      if (remaining <= 0) throw new Error("Session expired");
      // A renewal capped by the delegation cannot extend the session.
      // Let the server deliver the terminal message at that deadline.
      if (message.kind === "renewed" && message.expires === expires) return;
      expires = message.expires;
      clearTimeout(renewal);
      renewal = setTimeout(() => {
        device.renew(message.renewalNonce).then((renew) => {
          if (socket.readyState === WebSocket.OPEN) {
            socket.send(encodeControl(renew));
          }
        }).catch(fail);
      }, remaining / 2);
      if (message.kind === "welcome") ready.resolve(message);
    } catch (error) {
      fail(error);
    }
  });
  const welcome = await ready.promise;
  const engine = new EngineSession(
    socket,
    kept &&
      {
        fill: (table) => kept.fill(table),
        refused: (of = space) => forgetPlans(of),
      },
  );
  if (firstView && welcome.offers?.includes("first-view")) {
    engine.prepareFirstView(firstView);
  }
  const driver = device.driver(socket, did, engine, base.host);
  // Genesis has its own request IDs on the driver's sequence.
  let requestId = 0xffff_ffff;
  const nextRequest = () => requestId--;
  const exchange = (request: Extract<SpaceRequest, { kind: "create" }>) =>
    exchangeGenesis(socket, driver, request, nextRequest);
  return {
    socket,
    homeRoot,
    profileRoot,
    defaultRoots,
    driver,
    exchange,
    engine,
    welcome,
    nextRequest,

    /**
     * Keeps the plans of a page for the next one, if the page is of the space
     * that this connection opened for. A failure only costs time then.
     */
    keepPlans(of: string, plans: Bytes) {
      if (!kept || of !== space) return;
      kept.keep(plans).catch((error) =>
        console.warn("Cannot keep the plans", error)
      );
    },

    /**
     * Removes the plans of a space, including one shown inline. The connection
     * does it itself when the server refuses a view. A
     * page calls it when the server does not find the page's address, which
     * is the answer to a person who may no longer read the space.
     */
    forgetPlans,

    /** Ends the session as a server does that needs a newer build (CONN-21). */
    update: () => finish({ kind: "closing", reason: "features" }),
  };
}

/** A connection owns one driver's subscription and request sequence. */
export type DeviceConnection = Awaited<ReturnType<typeof connectDevice>>;

const GENESIS_DEFAULT_RETRY_MS = 250;
const GENESIS_MAX_RETRY_MS = 2_000;

function waitForRetry(socket: WebSocket, ms: number): Promise<void> {
  return new Promise((resolve, reject) => {
    if (socket.readyState >= WebSocket.CLOSING) {
      reject(new Error("Connection closed"));
      return;
    }
    const onClose = () => {
      clearTimeout(timer);
      reject(new Error("Connection closed"));
    };
    const timer = setTimeout(() => {
      socket.removeEventListener?.("close", onClose);
      resolve();
    }, ms);
    socket.addEventListener?.("close", onClose, { once: true });
  });
}

function receiveWithTimeout<T>(
  promise: Promise<T>,
  remainingMs: number,
  late: Error,
): Promise<T> {
  if (remainingMs <= 0) return Promise.reject(late);
  let timer: ReturnType<typeof setTimeout> | undefined;
  return Promise.race([
    promise.finally(() => clearTimeout(timer)),
    new Promise<never>((_, reject) => {
      timer = setTimeout(() => reject(late), remainingMs);
    }),
  ]);
}

/**
 * Matches the creation result on a socket that can also carry view updates.
 * Retries `busy` refusals or busy creation replies (such as on-demand
 * placement in a distributed router) using a fresh request ID per attempt.
 *
 * The first reply has to arrive within `maxWaitMs`. The first busy one starts
 * that time again for the retries, and `DirectoryBusy` is thrown at its end.
 */
export async function exchangeGenesis(
  socket: WebSocket,
  driver: RowDriver,
  request: Extract<SpaceRequest, { kind: "create" }>,
  nextRequest?: () => number,
  options?: { maxWaitMs?: number },
) {
  const maxWaitMs = options?.maxWaitMs ?? SETTLE_BUDGET_MS;
  let deadline = performance.now() + maxWaitMs;
  let late: Error = new Error(
    "The server did not answer the space creation request.",
  );
  let current = request;
  let fallbackId = request.requestId;
  while (true) {
    let index = driver.messages.length;
    socket.send(encodeSpaceMessage(current));
    let retryAfterMs: number | undefined;
    while (true) {
      const reply = await receiveWithTimeout(
        driver.receive(index++),
        deadline - performance.now(),
        late,
      );
      if (!("requestId" in reply) || reply.requestId !== current.requestId) {
        continue;
      }
      if (reply.kind === "created") {
        if (reply.result.kind === "created") return reply;
        if (reply.result.kind === "busy") {
          retryAfterMs = reply.result.retryAfterMs;
          break;
        }
        throw new Error("The server declined to create this space.");
      }
      if (reply.kind === "refusal") {
        if (reply.reason === "busy") {
          retryAfterMs = reply.retryAfterMs;
          break;
        }
        throw new Error("The server declined to create this space.");
      }
    }
    if (!(late instanceof DirectoryBusy)) {
      deadline = performance.now() + maxWaitMs;
      late = new DirectoryBusy();
    }
    const remaining = deadline - performance.now();
    if (remaining <= 0) throw late;
    const delay = Math.min(
      remaining,
      Math.max(
        1,
        Math.min(
          retryAfterMs && retryAfterMs > 0
            ? retryAfterMs
            : GENESIS_DEFAULT_RETRY_MS,
          GENESIS_MAX_RETRY_MS,
        ),
      ),
    );
    await waitForRetry(socket, delay);
    if (performance.now() >= deadline) throw late;
    const nextId = nextRequest ? nextRequest() : --fallbackId;
    current = { ...current, requestId: nextId };
  }
}

/** Finds a space's permanent instance, waiting while the space is busy. */
function spaceInstanceSettled(driver: Pick<RowDriver, "spaceInstance">) {
  return lookupSettled(() => driver.spaceInstance());
}

/**
 * Sends one verb to `instance` until the server settles it, and returns what it
 * committed. Throws an error starting with `failure` if it did not commit.
 */
async function commitSettled(
  driver: Pick<RowDriver, "event" | "invoke">,
  instance: string,
  handler: number,
  args: ReadonlyMap<number, ResultValue>,
  failure: string,
) {
  const outcome = await invokeSettled(
    driver,
    driver.event(handler, spaceArguments(args), undefined, { instance }),
  );
  if (outcome.kind !== "committed") {
    throw new Error(
      failure + " " + handler + " " + outcome.kind +
        ("reason" in outcome ? " " + outcome.reason.class : ""),
    );
  }
  return outcome.result;
}

/**
 * Establishes the local revocation authority and its advertised Home root.
 * Only this short-lived session signs as the principal. Waits while Home is
 * moving or waking, and throws `DirectoryBusy` if that takes too long.
 */
export async function registerHome(
  { base, identity, channels }: Deployment,
  key: SigningKey,
) {
  const space = spaceDigest(key.did);
  const { socket, homeRoot, profileRoot, defaultRoots } =
    await channels?.open(true) ??
      await directorySocket(
        base.href,
        identity,
      );
  let driver: RowDriver | undefined;
  try {
    driver = await RowDriver.authenticate(socket, space, key, identity, {
      releaseSession: !!channels,
      authority: base.host,
    });
    const [result, existing] = await Promise.all([
      resolveSettled(driver, `cf://${base.host}/${key.did}/~space`),
      homeRoot
        ? resolveSettled(driver, `cf://${base.host}/${key.did}/~root`)
        : undefined,
    ]);
    if (result.kind === "unavailable" || existing?.kind === "unavailable") {
      throw new DirectoryBusy();
    }
    if (result.kind === "notFound") {
      let createRequestId = 0xffff_ffff;
      await exchangeGenesis(
        socket,
        driver,
        {
          kind: "create",
          requestId: createRequestId--,
          genesis: signGenesis(key, key.did, homeRoot),
        },
        () => createRequestId--,
      );
    }
    // A miss can race another tab creating Home. Check again after genesis.
    await Promise.all([
      spaceInstanceSettled(driver),
      result.kind === "found" && existing?.kind === "found"
        ? undefined
        : ensurePersonalRoot({ base, identity }, {
          driver,
          homeRoot,
          profileRoot,
          defaultRoots,
        }),
    ]);
  } finally {
    if (driver) await driver.close();
    else socket.close();
  }
}

/**
 * Completes installation for a personal space with the advertised Home lineage.
 * Waits while the space is moving or waking, and throws `DirectoryBusy` if that
 * takes too long.
 */
export async function ensurePersonalRoot(
  { base, identity }: Deployment,
  { driver, homeRoot, profileRoot, defaultRoots }: Pick<
    DeviceConnection,
    "driver" | "homeRoot" | "profileRoot" | "defaultRoots"
  >,
) {
  if (!homeRoot) return;
  const address = `cf://${base.host}/${driver.principal}/~root`;
  const root = await resolveSettled(driver, address);
  if (root.kind === "found") return;
  if (root.kind === "unavailable") throw new DirectoryBusy();
  const instance = await spaceInstanceSettled(driver);
  // A personal space can have a custom lineage or no declared root.
  const metadata = await lookupSettled(() => driver.read(2, { instance }));
  const declared = metadata.edits.find((e) => e.kind === "update")?.fields
    .get(2)?.value;
  if (declared?.kind !== "bytes" || declared.value.toHex() !== homeRoot) {
    return;
  }
  await installHome(
    driver,
    instance,
    homeRoot,
    identity,
    profileRoot,
    defaultRoots?.home,
  );
  const installed = await resolveSettled(driver, address);
  if (installed.kind === "unavailable") throw new DirectoryBusy();
  if (
    installed.kind !== "found" || installed.target.kind !== "instance" ||
    installed.space !== spaceDigest(driver.principal) ||
    installed.target.lineage !== homeRoot
  ) {
    throw new Error("Home installation failed");
  }
}

/** Selects a follow by its row, or by what it follows. */
type FollowTarget =
  | { kind: "id"; follow: string }
  | { kind: "match"; lineage: string; source: string; publisher: string };

/**
 * Waits for a review follow row in view 17 to stage its release number. Reads
 * the view again from the start if the space moves meanwhile.
 */
export function stagedFollowRelease(
  driver: Pick<RowDriver, "describe" | "follow">,
  instance: string,
  target: FollowTarget,
) {
  return lookupSettled(() => followRelease(driver, instance, target));
}

/** Helper for `stagedFollowRelease()`, which follows the view once. */
async function followRelease(
  driver: Pick<RowDriver, "describe" | "follow">,
  instance: string,
  target: FollowTarget,
): Promise<{ readonly kind: "bytes"; readonly value: Bytes }> {
  const description = await driver.describe(instance);
  let followId = target.kind === "id" ? target.follow : undefined;
  for await (const { subId: sub, message } of driver.follow(instance, 17)) {
    const rows = decodeRows(message, sub, description);
    if (rows.hasMore) throw new Error("Incomplete follows");
    if (
      target.kind === "id" && message.kind === "first" &&
      !rows.edits.some((e) => e.kind === "update" && e.id === target.follow)
    ) {
      throw new Error("Missing follow");
    }
    for (const edit of rows.edits) {
      if (edit.kind !== "update") continue;
      if (!followId && target.kind === "match") {
        const active = edit.fields.get(3)?.value;
        const id = edit.fields.get(4)?.value;
        const from = edit.fields.get(5)?.value;
        const pub = edit.fields.get(6)?.value;
        if (
          active?.kind === "bool" && active.value &&
          id?.kind === "bytes" && id.value.toHex() === target.lineage &&
          from?.kind === "bytes" && from.value.toHex() === target.source &&
          pub?.kind === "bytes" && pub.value.toHex() === target.publisher
        ) {
          followId = edit.id;
        }
      }
      if (!followId || edit.id !== followId) continue;
      // A staging delta carries only changed columns. The follow ID
      // binds it to the publisher and lineage in the original event.
      const active = edit.fields.get(3)?.value;
      if (active?.kind === "bool" && !active.value) {
        throw new Error("Follow withdrawn");
      }
      const state = edit.fields.get(17)?.value;
      if (state?.kind !== "text" || state.value === "unavailable") continue;
      const number = edit.fields.get(22)?.value;
      if (state.value !== "staged" || number?.kind !== "bytes") {
        throw new Error("Release unavailable");
      }
      return { kind: "bytes", value: number.value };
    }
    if (message.kind === "first" && !followId) {
      throw new Error("Missing follow");
    }
  }
  throw new Error("Follows unavailable");
}

const bytes = (hex: string): ResultValue => ({
  kind: "bytes",
  value: Uint8Array.fromHex(hex),
});

/** Returns a function that calls a verb of a space instance. */
function spaceCaller(driver: RowDriver, instance: string, failure: string) {
  return (handler: number, ...args: [number, ResultValue][]) =>
    commitSettled(driver, instance, handler, new Map(args), failure);
}

/** Calls a verb on the space being set up. */
type SpaceCall = ReturnType<typeof spaceCaller>;

/**
 * Follows the deployment's releases of `lineage`, without a hold and with
 * their sources. In `review`, a release waits until an owner applies it. In
 * `auto`, the server installs it.
 */
function followSystem(
  call: SpaceCall,
  lineage: string,
  source: RootSource,
  mode: "auto" | "review",
) {
  return call(
    25,
    [1, bytes(lineage)],
    [2, bytes(spaceDigest(source.space))],
    [3, bytes(spaceDigest(source.publisher))],
    [4, { kind: "enum", value: mode === "auto" ? 0 : 1 }],
    [5, bytes("00".repeat(8))],
    [6, { kind: "bool", value: true }],
  );
}

/** Applies the staged release and enables later automatic updates. */
async function installSystem(
  driver: RowDriver,
  instance: string,
  call: SpaceCall,
  lineage: string,
  source: RootSource,
) {
  const follow = await followSystem(call, lineage, source, "review");
  if (follow.kind !== "value" || follow.value.kind !== "bytes") {
    throw new Error("Missing system follow");
  }
  const number = await stagedFollowRelease(driver, instance, {
    kind: "id",
    follow: follow.value.value.toHex(),
  });
  await call(27, [1, bytes(lineage)], [2, number]);
  await followSystem(call, lineage, source, "auto");
}

/** Purpose numbers in the space instance's creation verb. */
enum RootPurpose {
  Home = 0,
  Profile = 1,
}

/** Creation uses the server's copy of the signed input declarations. */
function instantiateDefault(
  call: SpaceCall,
  lineage: string,
  purpose: RootPurpose,
) {
  return call(
    spaceVerbs.instantiate,
    [1, bytes(lineage)],
    [2, { kind: "record", fields: new Map() }],
    [3, { kind: "bool", value: true }],
    [5, { kind: "enum", value: purpose }],
  );
}

/** Installs a new Home or creates the missing root of an installed Home. */
async function installHome(
  driver: RowDriver,
  instance: string,
  lineage: string,
  identity: string,
  profileRoot?: string,
  source?: RootSource,
) {
  const call = spaceCaller(driver, instance, "Home setup refused");

  const installed = async () => {
    const rows = await lookupSettled(() => driver.read(8, { instance }));
    if (rows.hasMore) throw new Error("Incomplete Home catalog");
    for (const row of rows.edits) {
      if (row.kind !== "update") continue;
      const id = row.fields.get(1)?.value, hash = row.fields.get(2)?.value;
      if (
        id?.kind === "bytes" && id.value.toHex() === lineage &&
        hash?.kind === "bytes"
      ) return hash.value.toHex();
    }
  };
  let plan = await installed();
  // Preserve the owner's follow settings. If setup stopped between applying
  // the release and enabling automatic updates, this leaves the Home in review.
  if (!plan) {
    await installSystem(
      driver,
      instance,
      call,
      lineage,
      source ?? { space: identity, publisher: identity },
    );
    plan = await installed();
  }
  if (!plan) throw new Error("Missing Home installation");
  if (source) {
    await instantiateDefault(call, lineage, RootPurpose.Home);
    return;
  }
  // A deployment that advertises only lineages expects the client to
  // supply the input numbers of its bundled Home.
  const { result } = await lookupSettled(() => driver.source(plan));
  if (result.kind !== "found" || !result.lock || result.planHash !== plan) {
    throw new Error("Home source unavailable");
  }
  const lock = JSON.parse(new TextDecoder().decode(result.lock));
  const owner = lock.exports.active["input:entry#Home.owner"];
  if (lock.lineage !== lineage || !Number.isInteger(owner)) {
    throw new Error("Missing Home owner input");
  }
  // An explicit empty seed materializes the authenticated owner binding.
  const fields = new Map<number, ResultValue>([[owner, {
    kind: "text",
    value: driver.principal,
  }]]);
  const profileInput = lock.exports.active["input:entry#Home.profileRoot"];
  if (profileRoot && Number.isInteger(profileInput)) {
    fields.set(profileInput, { kind: "text", value: profileRoot });
  }
  await call(
    spaceVerbs.instantiate,
    [1, bytes(lineage)],
    [2, { kind: "record", fields }],
    [3, { kind: "bool", value: true }],
    [4, { kind: "bytes", value: new TextEncoder().encode("[]") }],
  );
}

/** Installs an advertised system pattern as the root of a freshly created space. */
async function installSystemRoot(
  driver: RowDriver,
  instance: string,
  lineage: string,
  identity: string,
  source?: RootSource,
) {
  const call = spaceCaller(driver, instance, "System root setup refused");

  await installSystem(
    driver,
    instance,
    call,
    lineage,
    source ?? { space: identity, publisher: identity },
  );
  if (source) {
    await instantiateDefault(call, lineage, RootPurpose.Profile);
    return;
  }
  await call(
    spaceVerbs.instantiate,
    [1, bytes(lineage)],
    [2, { kind: "record", fields: new Map() }],
    [3, { kind: "bool", value: true }],
  );
}

/**
 * Adds a profile space to a persona's Home. Either space can still be moving
 * or waking when it is asked for, so each request waits for its answer to
 * settle.
 */
export async function registerProfile(
  driver: Pick<RowDriver, "describe" | "event" | "invoke" | "resolve">,
  homeAddress: string,
  profileAddress: string,
) {
  const resolvedProfile = await resolveSettled(driver, profileAddress);
  const resolvedHome = await resolveSettled(driver, homeAddress);
  if (
    resolvedProfile.kind !== "found" ||
    resolvedProfile.target.kind !== "instance" ||
    resolvedHome.kind !== "found" ||
    resolvedHome.target.kind !== "instance"
  ) {
    throw new Error("Could not resolve persona profile or Home root");
  }
  const homeApi = await describeSettled(driver, resolvedHome.entity);
  const addProfile = homeApi.exports.find((e) =>
    e.kind === "verb" && e.name === "addProfile"
  );
  if (addProfile?.kind !== "verb" || addProfile.event.kind !== "record") {
    throw new Error("Home does not expose addProfile");
  }
  const targetField = addProfile.event.fields.find((f) =>
    f.name === "target" && f.type.kind === "instance"
  );
  const rootField = addProfile.event.fields.find((f) => f.name === "root");
  if (!targetField || !rootField) {
    throw new Error("Home addProfile is missing required fields");
  }
  const w = new FrameWriter("payload");
  w.u32(2);
  w.u32(rootField.id);
  w.u8(4);
  w.text(profileAddress);
  w.u32(targetField.id);
  w.u8(29);
  w.bytes(Uint8Array.fromHex(resolvedProfile.space));
  w.bytes(Uint8Array.fromHex(resolvedProfile.entity));
  const added = await invokeSettled(
    driver,
    driver.event(
      addProfile.id,
      w.finish(),
      crypto.getRandomValues(new Uint8Array(16)).toHex(),
      {
        instance: addProfile.origin?.instance ?? resolvedHome.entity,
        planHash: addProfile.origin?.planHash ?? homeApi.planHash,
      },
    ),
  );
  if (added.kind !== "committed") {
    throw new Error("Registering persona profile in Home failed");
  }
}

/**
 * Mints an `IDENT-11` persona principal controlled by `device.rootPrincipal`,
 * sets up its Home and default-public Profile space, issues an `IDENT-24`
 * `reads-for` delegation from the person's root key, and discards the persona key.
 * `opened` opens each session, and decides whether to wait for a server that is
 * unavailable.
 */
export async function mintPersona(
  deployment: Deployment,
  device: DeviceIdentity,
  prompt: RootPrompt,
  label: string,
  opened: <T>(open: () => Promise<T>) => Promise<T>,
) {
  const personaKey = new SigningKey();
  const principal = personaKey.did;
  const control = encodeDelegation(issueDelegation(personaKey, {
    delegate: device.rootPrincipal,
    kind: "represents",
    scope: fullScope,
    notBefore: BigInt(Date.now()),
  }));
  // Create the persona's Home space with the persona key before discarding it.
  await opened(() =>
    registerHome({ ...deployment, channels: undefined }, personaKey)
  );
  // Record the control statement in the persona's Home space while the key exists.
  const { setupDriver, profileRoot, defaultRoots } = await opened(async () => {
    const { socket, profileRoot, defaultRoots } = await directorySocket(
      deployment.base.href,
      deployment.identity,
    );
    try {
      const setupDriver = await RowDriver.authenticate(
        socket,
        spaceDigest(principal),
        personaKey,
        deployment.identity,
        { authority: deployment.base.host },
      );
      return { setupDriver, profileRoot, defaultRoots };
    } catch (error) {
      socket.close();
      throw error;
    }
  });
  try {
    const spaceInst = await spaceInstanceSettled(setupDriver);
    const api = await describeSettled(setupDriver, spaceInst);
    const recordVerb = api.exports.find((e) =>
      e.kind === "verb" && e.name === "record-delegation"
    );
    if (recordVerb) {
      await commitSettled(
        setupDriver,
        spaceInst,
        recordVerb.id,
        new Map([[1, { kind: "bytes", value: control }]]),
        "Failed to record persona control statement",
      );
    }
  } finally {
    await setupDriver.close();
  }
  const readsFor = await device.issueReadsFor(principal, prompt);
  // Verify delegated access through the control statement without the persona key.
  const personaDevice = device.asPersona({ principal, control, readsFor });
  let profileAddress = "";
  if (profileRoot) {
    const genesis = newSpace(principal, profileRoot);
    const profileSpaceHex = genesis.space;
    const profileDid = didFromDigest(Uint8Array.fromHex(profileSpaceHex));
    const noopEnd = () => Promise.resolve();
    const homeConn = await opened(() =>
      connectDevice(deployment, personaDevice, principal, noopEnd)
    );
    try {
      const created = await homeConn.exchange({
        kind: "create",
        requestId: homeConn.nextRequest(),
        genesis,
      });
      if (created.kind !== "created" || created.result.kind !== "created") {
        throw new Error("Persona profile creation refused");
      }
      const profileConn = await opened(() =>
        connectDevice(deployment, personaDevice, profileDid, noopEnd)
      );
      try {
        const profileInst = await spaceInstanceSettled(profileConn.driver);
        await installSystemRoot(
          profileConn.driver,
          profileInst,
          profileRoot,
          deployment.identity,
          defaultRoots?.profile,
        );
        const grantArgs = spaceArguments(
          new Map<number, ResultValue>([
            [1, { kind: "bytes", value: new Uint8Array() }],
            [2, { kind: "enum", value: 1 }],
          ]),
        );
        const [proof] = await personaDevice.reviewBatch(
          [{
            space: profileSpaceHex,
            verbId: spaceVerbs.grant,
            arguments: grantArgs,
          }],
          "Create public persona profile",
          `Everyone (any authenticated user on this deployment) will have reader access to this profile space (${profileDid}).`,
        );
        try {
          const granted = await profileConn.driver.invokeReviewed(
            proof,
            crypto.getRandomValues(new Uint8Array(16)).toHex(),
          );
          if (granted.kind !== "committed") {
            throw new Error("Granting public read on persona profile failed");
          }
        } finally {
          proof.dispose();
        }
      } finally {
        profileConn.socket.close();
      }
      profileAddress = `cf://${deployment.base.host}/${profileDid}/~root`;
      await registerProfile(
        homeConn.driver,
        `cf://${deployment.base.host}/${principal}/~root`,
        profileAddress,
      );
    } finally {
      homeConn.socket.close();
    }
  }
  return {
    principal,
    control: control.toBase64(),
    readsFor: readsFor.toBase64(),
    profileAddress,
    label: label.trim(),
  };
}
