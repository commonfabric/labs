/** Device credentials and the signing operations available to a row shell. */

import {
  binaryRecords,
  forgetPlans,
  KeptPlans,
  preparePlans,
  recordBytes,
  updatePlanOwner,
} from "@commonfabric/client/host";
import { isPlainObject } from "@commonfabric/js-values/types";
import {
  type Bytes,
  type Challenge,
  type CoreSupport,
  encodeControl,
  encodeSpaceMessage,
  genesisSigningBytes,
  type Open,
  openKeys,
  type ReviewedVerb,
  type Welcome,
} from "@commonfabric/client/protocol";

import {
  rememberServerKey,
  welcomeServerKey,
} from "../../../client/src/host/session-sockets.ts";
import { bindSigningSocket } from "../../../client/src/host/transport.ts";
import {
  checkedWelcome,
  type Feature,
  interactionFeatures,
  sessionAnchor,
} from "../../../client/src/trusted/interaction.ts";
import type { EngineSession } from "../../../client/src/driver/engine.ts";
import {
  DirectoryBusy,
  RowDriver,
  RowUnavailable,
} from "../../../client/src/driver/mod.ts";
import {
  decodeDelegation,
  detachDelegation,
  DeviceKey,
  didFromDigest,
  encodeDelegation,
  encodeRevocation,
  encodeScope,
  fullScope,
  holdsOn,
  issueDelegation,
  parseDid,
  proveOpen,
  proveRenewal,
  type Scope,
  type SessionKey,
  SigningKey,
  signRevocation,
  verifyChain,
  verifyDelegation,
  verifyReadsFor,
  verifySignature,
  verifyWelcome,
} from "../../../client/src/identity/mod.ts";
import {
  confirmAction,
  type Review,
} from "../../../client/src/trusted/review.ts";
import { confirmInShell, reviewedAction } from "./confirmation.ts";
import { signingKeyFromSeed } from "./recovery-phrase.ts";

/** Default lifetime of browser device and profile read grants. */
export const browserGrantLifetimeMs = 30n * 86_400_000n;

/**
 * Longest lifetime of a device delegation where the browser cannot hold the
 * device's key and stores a seed, which a script of the origin can copy.
 */
const seedGrantLifetimeMs = 7n * 86_400_000n;

/**
 * What a device may do for its person: everything but delegate further, so
 * that nobody who signs with the device's key can pass its access on.
 */
export const deviceScope: Scope = Object.freeze({
  ...fullScope,
  further: false,
});

/** Converts an authenticated space or principal DID to its wire digest. */
export function spaceDigest(did: string) {
  const bytes = parseDid(did);
  if (!bytes) throw new Error("Invalid space DID");
  return bytes.toHex();
}

export { didFromDigest, DirectoryBusy, RowDriver, RowUnavailable };

/** Creates a new key for a space, retaining only its signed genesis. */
export function newSpace(principal: string, root?: string) {
  return signGenesis(new SigningKey(), principal, root);
}

/** Signs a genesis with the key that names its space. */
export function signGenesis(key: SigningKey, principal: string, root?: string) {
  const genesis = {
    ...(root ? { root } : {}),
    space: spaceDigest(key.did),
    firstOwner: spaceDigest(principal),
    createdAtMs: BigInt(Date.now()),
  };
  return {
    ...genesis,
    spaceKey: key.publicKey.toHex(),
    signature: key.signCoseSign1(genesisSigningBytes(genesis)).toHex(),
  };
}

/** Imports a raw 32-byte identity key file and clears the temporary bytes. */
export async function readKeyFile(file: File) {
  if (file.size !== 32) throw new Error("Expected a 32-byte identity file");
  return signingKeyFromSeed(new Uint8Array(await file.arrayBuffer()));
}

/**
 * Where the page stores a device with a seed. Builds from before the browser
 * held keys read only this key, and stop at a record without a seed.
 */
const seedKey = "cf.row.device.v1";

/**
 * Where the page stores a device whose key the browser holds. `placeholder()`
 * is then under `seedKey`.
 */
const heldKey = "cf.row.device.v2";
const deviceKeys = [seedKey, heldKey] as const;
const actions = {
  1: "Grant",
  2: "Revoke",
  4: "Delete",
  5: "Invite",
  6: "Recover",
} as const;
const utf8 = new TextEncoder();

type StoragePort = Pick<Storage, "getItem" | "removeItem">;

/** The part of a stored device that holds its key. */
type StoredKey = { deviceKey: DeviceKey["record"] } | { deviceSeed: Bytes };

/**
 * Makes a device's key. The browser holds it where it can, and otherwise the
 * page stores its seed.
 */
async function newDeviceKey(): Promise<{ key: SessionKey; stored: StoredKey }> {
  const held = await DeviceKey.generate();
  if (held) return { key: held, stored: { deviceKey: held.record } };
  const deviceSeed = crypto.getRandomValues(new Uint8Array(32));
  return { key: new SigningKey(deviceSeed), stored: { deviceSeed } };
}

/**
 * Reads the key of a stored device. A saved seed becomes a key the browser
 * holds, under the same identifier, where the browser can hold it.
 *
 * @returns The key, what to store for it, and the seed it was read from.
 */
async function restoreDeviceKey(
  { deviceKey, deviceSeed }: Record<string, unknown>,
): Promise<{ key: SessionKey; stored: StoredKey; seed?: Bytes }> {
  if (deviceKey !== undefined) {
    const key = DeviceKey.restore(deviceKey);
    return { key, stored: { deviceKey: key.record } };
  }
  if (!recordBytes(deviceSeed) || deviceSeed.length !== 32) {
    throw new Error("Invalid stored device");
  }
  const held = await DeviceKey.fromSeed(deviceSeed);
  return held
    ? { key: held, stored: { deviceKey: held.record }, seed: deviceSeed }
    : {
      key: new SigningKey(deviceSeed),
      stored: { deviceSeed },
      seed: deviceSeed,
    };
}

/**
 * Makes the record that stands under `seedKey` for a device with a held key. A
 * build that reads only `seedKey` finds an expired link there, so it asks the
 * person to sign in. Where that build signs in or out, it replaces or removes
 * this record, and the device with the held key counts no longer. The key and
 * the link belong to nobody.
 */
function placeholder() {
  const deviceSeed = crypto.getRandomValues(new Uint8Array(32));
  return {
    principal: "",
    deviceSeed,
    chain: [encodeDelegation(issueDelegation(new SigningKey(), {
      kind: "represents",
      delegate: new SigningKey(deviceSeed.slice()).did,
      server: new SigningKey().did,
      scope: deviceScope,
      notBefore: 0n,
      expires: 1n,
    }))],
    held: true,
  };
}

/** Returns the stored device of the records under `deviceKeys`. */
function storedDevice([record, held]: readonly unknown[]) {
  return isPlainObject(record) && record.held === true ? held : record;
}

/** Returns the delegation in a stored device record, or nothing in any other. */
function storedLink(record: unknown) {
  if (!isPlainObject(record)) return;
  const { chain } = record;
  if (!Array.isArray(chain) || !recordBytes(chain[0])) return;
  return decodeDelegation(chain[0]);
}

/** Returns the identifier of the key that a stored device's link names. */
function linkedKey(record: unknown) {
  try {
    return storedLink(record)?.delegate;
  } catch {
    // A build with another statement format saved this link.
    return undefined;
  }
}

/**
 * Changes the stored device, wherever it is, while no other tab can. The plans
 * that the device kept stay only where its link names the same key before and
 * after. An older build that signs a person in or out keeps no plans and
 * leaves the record under `heldKey`, so that record has to name the key too.
 */
async function updateDevice(
  storage: StoragePort,
  change: (device: unknown) => unknown,
) {
  await updatePlanOwner(storage, deviceKeys, (records) => {
    const device = storedDevice(records);
    const next = change(device);
    if (next === undefined) return { link: [], plansStay: false };
    const did = linkedKey(next);
    const plansStay = did !== undefined &&
      linkedKey(device) === did &&
      (records[1] === undefined || linkedKey(records[1]) === did);
    const link = next === device
      ? records
      : isPlainObject(next) && "deviceKey" in next
      ? [placeholder(), next]
      : [next, undefined];
    return { link, plansStay };
  });
}

/**
 * Changes the stored device where that is possible, and returns whether it
 * was. A record that stays still opens the device, and the next load tries
 * again.
 */
async function tryUpdateDevice(
  storage: StoragePort,
  change: (device: unknown) => unknown,
) {
  try {
    await updateDevice(storage, change);
    return true;
  } catch (error) {
    console.error("Could not replace the stored device", error);
    return false;
  }
}

/** Replaces the stored device, and any copy of an older build. */
async function storeDevice(
  storage: StoragePort,
  device: { principal: string; chain: Bytes[] } & StoredKey,
) {
  await updateDevice(storage, () => device);
  storage.removeItem(seedKey);
}

/** Whether `device` is a stored device whose link names the key `did`. */
function namesKey(
  device: unknown,
  did: string,
): device is Record<string, unknown> {
  return isPlainObject(device) && storedLink(device)?.delegate === did;
}

/** Erases the seed of a key that has been stored. */
function eraseSeed(stored: StoredKey) {
  if ("deviceSeed" in stored) stored.deviceSeed.fill(0);
}

/** Authenticator prompt scoped to a single issuance or revocation. */
export type RootPrompt = () => Promise<SigningKey>;

/** Public statements submitted to the issuer's home space. */
export type RecordStatement = (
  verb: "record-delegation" | "revoke-delegation",
  bytes: Bytes,
) => Promise<void>;

/** Returns a host's proof payload bound to one shell, origin and space. */
export function hostProofBytes(
  challenge: string,
  origin: string,
  space: string,
) {
  return utf8.encode(
    "cf-row/host-v2\0" + JSON.stringify([challenge, origin, space]),
  );
}

/**
 * Longest lifetime of a delegation to `key`, or `undefined` where the browser
 * holds the key and only the issuer bounds the lifetime.
 */
function longestLifetime(key: SessionKey) {
  return key instanceof SigningKey ? seedGrantLifetimeMs : undefined;
}

/**
 * Checks every part of a `represents` statement for `key` that another
 * program signed, and returns it decoded.
 *
 * @param scopes The scopes the statement may have.
 * @throws Error naming the first part that does not hold.
 */
function hostStatement(
  statement: Bytes,
  key: SessionKey,
  principal: string,
  scopes: readonly Scope[],
  time: bigint,
  server?: string,
) {
  const link = decodeDelegation(statement);
  const { expires } = link;
  const longest = longestLifetime(key);
  const scope = encodeScope(link.scope).toHex();
  const problem = link.kind !== "represents"
    ? "is not a `represents` delegation"
    : link.delegate !== key.did
    ? "names another device key"
    : link.issuer !== principal || principal === key.did
    ? "is not from the expected principal"
    : link.server === undefined
    ? "names no server"
    : server !== undefined && link.server !== server
    ? "is for another server"
    : !scopes.some((allowed) => encodeScope(allowed).toHex() === scope)
    ? "has another scope"
    : longest !== undefined && expires !== undefined &&
        expires - link.notBefore > longest
    ? "lasts longer than 7 days for a key this browser cannot hold"
    : time < link.notBefore
    ? "is not valid yet"
    : expires !== undefined && time >= expires
    ? "has expired"
    : !verifyDelegation(link, time)
    ? "has an invalid signature"
    : undefined;
  if (expires === undefined) {
    throw new Error("The device delegation does not expire");
  }
  if (problem) throw new Error("The device delegation " + problem);
  return { link, expires };
}

/** Choices a page states about the delegation it waits for. */
export interface AcceptOptions {
  /** The scope the host was asked for. It defaults to `deviceScope`. */
  scope?: Scope;

  /** The identity of the deployment the page connects to, where it knows it. */
  server?: string;

  /** The clock that tests the statement's times. */
  now?: () => bigint;
}

/**
 * A key this page made for a host to delegate to. The host reads `did`, has
 * a `represents` statement signed for it wherever the person's key is, which
 * names the deployment the page connects to, and passes the statement to
 * `accept`. `DeviceIdentity.request` makes one.
 */
export interface DeviceRequest {
  /** The key's identifier, which the host names as the delegate. */
  readonly did: string;

  /**
   * Longest time from `notBefore` to `expires`, in milliseconds, that
   * `accept` takes. It is `undefined` where the browser holds the key, and 7
   * days where the page has to store a seed. It bounds renewals too.
   */
  readonly longestLifetimeMs?: bigint;

  /**
   * Verifies `statement` in full and stores the device with it, for
   * `DeviceIdentity.restore` after a reload. The page tests the times
   * against its own clock, so a host gives `notBefore` a margin for the
   * difference between its clock and the page's.
   *
   * @throws Error when the statement is not a current `represents`
   * delegation from `principal` to this key with the expected scope, when it
   * lasts longer than `longestLifetimeMs`, when it names no server or another than the page connects to, or when this
   * request has already accepted one.
   */
  accept(
    statement: Bytes,
    principal: string,
    options?: AcceptOptions,
  ): Promise<DeviceIdentity>;
}

/** Verified `IDENT-11` control statement and optional `IDENT-24` read grant. */
export interface PersonaSession {
  /** Persona principal DID named as issuer of the control statement. */
  principal: string;

  /** Encoded `represents` control statement (`principal -> person`, no expiry). */
  control: Bytes;

  /** Optional encoded `reads-for` delegation (`person -> principal`, `reader`). */
  readsFor?: Bytes;
}

/** Loads and verifies a single device link before using its key. */
export class DeviceIdentity {
  readonly #key: SessionKey;
  readonly #principal: string;
  readonly #server: string;
  readonly #persona?: PersonaSession;
  readonly #storage?: StoragePort;
  readonly #renewed = new Set<() => void>();
  #statement: Bytes;
  #home?: (homeRoot?: string) => Bytes;
  #scope: Scope;
  #expires: bigint;
  #readsForExpires?: bigint;
  #now: () => bigint;

  private constructor(
    key: SessionKey,
    statement: Bytes,
    principal: string,
    now: () => bigint,
    storage?: StoragePort,
    persona?: PersonaSession,
  ) {
    const link = decodeDelegation(statement);
    if (
      link.kind !== "represents" || link.expires === undefined ||
      link.server === undefined || link.issuer !== principal ||
      principal === key.did
    ) throw new Error("Invalid device identity");
    let expires = link.expires;
    let readsForExpires: bigint | undefined;
    if (persona) {
      const control = decodeDelegation(persona.control);
      if (
        control.kind !== "represents" || control.expires !== undefined ||
        control.issuer !== persona.principal || control.delegate !== principal
      ) {
        throw new Error("Invalid persona control statement");
      }
      const authority = verifyChain(
        [control, link],
        key.did,
        undefined,
        now(),
        () => false,
      );
      if (persona.readsFor) {
        const grant = decodeDelegation(persona.readsFor);
        if (!holdsOn(grant, link.server)) {
          throw new Error("The persona's read grant is for another server");
        }
        verifyReadsFor(
          authority,
          grant,
          now(),
          () => false,
        );
        readsForExpires = grant.expires;
        if (readsForExpires !== undefined && readsForExpires < expires) {
          expires = readsForExpires;
        }
      }
    } else {
      verifyChain([link], key.did, undefined, now(), () => false);
    }
    this.#scope = link.scope;
    this.#expires = expires;
    this.#readsForExpires = readsForExpires;
    this.#now = now;
    this.#key = key;
    this.#statement = statement;
    this.#principal = principal;
    this.#server = link.server;
    this.#persona = persona
      ? {
        principal: persona.principal,
        control: persona.control.slice(),
        readsFor: persona.readsFor?.slice(),
      }
      : undefined;
    this.#storage = storage;
  }

  /** Acting principal of sessions opened with this identity. */
  get principal() {
    return this.#persona?.principal ?? this.#principal;
  }

  /** Underlying person's root identifier, even when acting as a persona. */
  get rootPrincipal() {
    return this.#principal;
  }

  /** The device key's identifier, which a renewal names as its delegate. */
  get did() {
    return this.#key.did;
  }

  /** Identity of the one deployment that takes the device's statement. */
  get server() {
    return this.#server;
  }

  /** When the current statement stops holding, in Unix milliseconds. */
  get expires() {
    return this.#expires;
  }

  /** Whether the device has at most one session left before expiry. */
  get needsRenewal() {
    return this.#expires - this.#now() <= 3_600_000n;
  }

  /**
   * Replaces the statement with a newer one before the current one expires.
   * The newer one must hold now, come from the same principal for this key
   * and server with the same scope, and expire later. It may give up the
   * permission to delegate further. A session open under
   * the old statement keeps it, and the server ends that session when the
   * old statement expires, so every listener `onRenewed` registered is told
   * to open its sessions again under the new one.
   *
   * @throws Error when the current statement has expired or the new one
   * does not hold.
   */
  async accept(statement: Bytes) {
    const time = this.#now();
    if (time >= this.#expires) throw new Error("Device access expired");
    const copy = statement.slice();
    const { link, expires } = hostStatement(
      copy,
      this.#key,
      this.#principal,
      [this.#scope, { ...this.#scope, further: false }],
      time,
      this.#server,
    );
    if (expires <= this.#expires) {
      throw new Error("The device delegation does not expire later");
    }
    // Of two renewals in flight, the one that expires later is kept.
    const did = this.#key.did;
    const earlier = (record: unknown) => {
      const saved = storedLink(record);
      return saved?.delegate === did && saved.expires !== undefined &&
        saved.expires < expires;
    };
    if (this.#storage) {
      await updateDevice(
        this.#storage,
        (current) =>
          isPlainObject(current) && earlier(current)
            ? { ...current, chain: [copy] }
            : current,
      );
    }
    if (expires <= this.#expires) return;
    this.#scope = link.scope;
    this.#statement = copy;
    this.#expires = expires;
    for (const listener of [...this.#renewed]) listener();
  }

  /** Calls `listener` after each renewal, until the returned function runs. */
  onRenewed(listener: () => void) {
    this.#renewed.add(listener);
    return () => {
      this.#renewed.delete(listener);
    };
  }

  /** Applies a renewed device link received by the source root identity. */
  #applySourceRenewal(statement: Bytes, sourceExpires: bigint) {
    this.#scope = decodeDelegation(statement).scope;
    this.#statement = statement.slice();
    this.#expires = this.#readsForExpires !== undefined &&
        this.#readsForExpires < sourceExpires
      ? this.#readsForExpires
      : sourceExpires;
    for (const listener of [...this.#renewed]) listener();
  }

  /** Returns a session identity acting as an `IDENT-11` persona controlled by this person. */
  asPersona(persona: PersonaSession) {
    const derived = new DeviceIdentity(
      this.#key,
      this.#statement,
      this.#principal,
      this.#now,
      this.#storage,
      persona,
    );
    const ref = new WeakRef(derived);
    const unsubscribe = this.onRenewed(() => {
      const target = ref.deref();
      if (!target) {
        unsubscribe();
        return;
      }
      target.#applySourceRenewal(this.#statement, this.#expires);
    });
    return derived;
  }

  /** Issues an `IDENT-24` `reads-for` delegation from the person's root key to a persona. */
  async issueReadsFor(
    delegate: string,
    prompt: RootPrompt,
    lifetimeMs = browserGrantLifetimeMs,
  ) {
    if (!parseDid(delegate) || delegate === this.#principal) {
      throw new Error("Invalid persona delegate");
    }
    return await this.#withRoot(prompt, (key) => {
      const notBefore = this.#now();
      return encodeDelegation(issueDelegation(key, {
        kind: "reads-for",
        delegate,
        server: this.#server,
        notBefore,
        expires: notBefore + lifetimeMs,
        scope: {
          spaces: [this.#principal],
          role: "reader",
          verbs: [],
          further: false,
        },
      }));
    });
  }

  /**
   * Starts to read the plans that this device kept for the pages of `space`.
   * They are all removed with the link, with its replacement by another device
   * key, and when `restore()` finds that it has expired.
   *
   * @returns The plans, or `undefined` for a device that is not stored.
   */
  keptPlans(space: string): KeptPlans | undefined {
    if (!this.#storage) return;
    const { server, principal, did } = this;
    return new KeptPlans(this.#storage, { server, principal, space }, {
      keys: deviceKeys,
      holds: (records) => storedLink(storedDevice(records))?.delegate === did,
    });
  }

  /**
   * Starts to read the plans that the device in `storage` kept for the pages
   * of `space`, or of the person's own space without one. `keptPlans()` of the
   * restored device then has them sooner.
   */
  static prepareKeptPlans(storage: object, space?: string): Promise<void> {
    return preparePlans(storage, deviceKeys, (records) => {
      const person = storedLink(storedDevice(records))?.issuer;
      return person && (space ?? spaceDigest(person));
    });
  }

  /** Binds an authenticated socket without exposing the device signing key. */
  driver(
    socket: WebSocket,
    did: string,
    engine?: EngineSession,
    authority?: string,
  ) {
    return RowDriver.directory(
      socket,
      spaceDigest(did),
      this.#key,
      engine,
      this.principal,
      authority,
    );
  }

  /**
   * Issues a signed open and checks the reply against its client nonce.
   * `started` is when the challenge arrived, on the page's clock.
   */
  async open(
    server: URL,
    identity: string,
    challenge: Challenge,
    core?: CoreSupport,
    understands: readonly Feature[] = ["base"],
    homeRoot?: string,
    started = performance.now(),
  ) {
    if (identity !== challenge.identity || !parseDid(identity)) {
      throw new Error("Unexpected deployment");
    }
    if (identity !== this.#server) {
      throw new Error("The device delegation is for another server");
    }
    const serverTime = challenge.time;
    const clientNonce = crypto.getRandomValues(new Uint8Array(16));
    const expectedPrincipal = this.principal;
    const links =
      (this.#persona
        ? [this.#persona.control, this.#statement]
        : [this.#statement]).map(detachDelegation);
    const readsFor = this.#persona?.readsFor &&
      detachDelegation(this.#persona.readsFor);
    const proof = await proveOpen(this.#key, challenge, server.host);
    const message: Open = {
      kind: "open",
      ...(core
        ? { clientKind: "engine" as const, core }
        : { clientKind: "row" as const }),
      ...interactionFeatures(
        [...understands, "release-session"],
        undefined,
        core,
      ),
      clientNonce: clientNonce.slice(),
      signingKey: this.#key.publicKey,
      signature: proof,
      chain: links.map((link) => link.statement),
      ...(readsFor ? { readsFor: readsFor.statement } : {}),
      keys: openKeys(
        (readsFor ? [...links, readsFor] : links).map((link) => link.issuerKey),
      ),
      ...(this.#home && { home: this.#home(homeRoot) }),
    };
    let used = false;
    return {
      message,
      accept: (welcome: Welcome, socket?: WebSocket) => {
        if (
          used || welcome.principal !== expectedPrincipal ||
          !verifyWelcome(
            identity,
            clientNonce,
            expectedPrincipal,
            welcomeServerKey(socket, welcome),
            welcome.serverSignature,
          )
        ) {
          throw new Error("Invalid device session");
        }
        rememberServerKey(socket, welcome);
        const anchor = sessionAnchor(
          identity,
          challenge.nonce,
          clientNonce,
          this.#key.publicKey,
        );
        const binding = checkedWelcome(
          encodeControl(welcome),
          welcome.session ?? 0,
          anchor,
          welcome.offers,
        );
        if (socket) {
          bindSigningSocket(
            socket,
            welcome,
            binding,
            this.#key,
            [],
            identity,
            server.host,
          );
        }
        used = true;
        this.#now = () =>
          serverTime + BigInt(Math.floor(performance.now() - started));
      },
    };
  }

  /** Signs a deployment's single-use renewal challenge. */
  async renew(nonce: Bytes) {
    return {
      kind: "renew" as const,
      signature: await proveRenewal(this.#key, nonce),
    };
  }

  /** Prompts for the issuer only while authorizing a home-space revocation. */
  async revoke(
    target: string | Bytes,
    prompt: RootPrompt,
    record: RecordStatement,
  ) {
    const copy = typeof target === "string" ? target : target.slice();
    const statement = await this.#withRoot(
      prompt,
      async () =>
        encodeRevocation(
          await signRevocation(this.#key, this.#principal, copy, [
            decodeDelegation(this.#statement),
          ], this.#now()),
        ),
    );
    await record("revoke-delegation", statement);
  }

  /** Grants a proven external key read access to exactly one space. */
  async delegate(
    request: {
      origin: string;
      challenge: string;
      space: string;

      /** The public key of the device that asks, which the grant names. */
      key: Bytes;

      /** That key's signature over `hostProofBytes()`, alone. */
      signature: Bytes;
      lifetimeMs: bigint;
    },
    prompt: RootPrompt,
    record: RecordStatement,
  ) {
    const { origin, challenge, space, key, signature, lifetimeMs } = request;
    const delegate = verifySignature(
      key,
      hostProofBytes(challenge, origin, space),
      signature,
    );
    if (
      delegate === undefined || !parseDid(space) ||
      delegate === this.#key.did || delegate === this.#principal ||
      lifetimeMs <= 0n || lifetimeMs > 3_600_000n
    ) throw new Error("Invalid delegation request");
    await confirmInShell(
      "Share read-only access?",
      [
        `${origin} will be able to read space …${space.slice(-10)} for ${
          Number(lifetimeMs) / 1000
        } seconds.`,
        `The receiving device (…${
          delegate.slice(-10)
        }) cannot make changes or share this access with others.`,
      ].join("\n"),
    );
    const statement = await this.#withRoot(prompt, (key) => {
      const notBefore = this.#now();
      if (notBefore >= this.#expires) throw new Error("Device access expired");
      return encodeDelegation(issueDelegation(key, {
        kind: "acts-for",
        delegate,
        server: this.#server,
        notBefore,
        expires: notBefore + lifetimeMs,
        scope: { spaces: [space], role: "reader", verbs: [], further: false },
      }));
    });
    await record("record-delegation", statement.slice());
    return statement;
  }

  /** Confirms the displayed template with the session's signing key. */
  async reviewPattern(fetchReview: () => Promise<Review>) {
    return await confirmAction(
      await fetchReview(),
      this.#key,
      () => Number(this.#now()),
    );
  }

  /** Confirms the frozen arguments that the directory driver will sign. */
  async reviewSpace(
    action: { space: string; verbId: ReviewedVerb; arguments: Bytes },
    describe: (verb: ReviewedVerb, args: Bytes) => string,
  ) {
    const { space, verbId } = action;
    const bytes = action.arguments.slice();
    const terms = bytes.slice();
    try {
      const details = space + "\n" + describe(verbId, terms);
      const gesture = await confirmInShell(
        "Confirm space action — " + actions[verbId],
        details,
        () => this.#now(),
      );
      return reviewedAction(space, verbId, bytes, Number(gesture));
    } catch (error) {
      bytes.fill(0);
      throw error;
    } finally {
      terms.fill(0);
    }
  }

  /** A single trusted gesture can authorize several separate grants. */
  async reviewBatch(
    actions: readonly {
      space: string;
      verbId: ReviewedVerb;
      arguments: Bytes;
    }[],
    title: string,
    details: string,
  ) {
    if (!details.trim()) throw new Error("Missing review details");
    const frozen = [];
    try {
      for (const { space, verbId, arguments: args } of actions) {
        frozen.push({ space, verbId, bytes: args.slice() });
      }
      const gesture = await confirmInShell(title, details, () => this.#now());
      return frozen.map(({ space, verbId, bytes }) =>
        reviewedAction(space, verbId, bytes, Number(gesture))
      );
    } catch (error) {
      for (const { bytes } of frozen) bytes.fill(0);
      throw error;
    }
  }

  /** Releases the transient signer before any public statement is recorded. */
  async #withRoot(
    prompt: RootPrompt,
    sign: (key: SigningKey) => Bytes | Promise<Bytes>,
  ) {
    const key = await prompt();
    if (key.did !== this.#principal) {
      throw new Error("Unexpected root identity");
    }
    return sign(key);
  }

  /**
   * Makes a key for a host to delegate to. The private key never leaves the
   * request or the device it accepts a statement for, and nothing is stored
   * until a statement is accepted. Any script of the page's origin can sign
   * with the stored key, and can copy it where the browser cannot hold it, so
   * a host serves nothing untrusted from that origin.
   */
  static async request(storage: StoragePort): Promise<DeviceRequest> {
    const { key, stored } = await newDeviceKey();
    let accepted = false;
    return {
      did: key.did,
      longestLifetimeMs: longestLifetime(key),
      async accept(
        statement,
        principal,
        { scope = deviceScope, server, now = () => BigInt(Date.now()) } = {},
      ) {
        if (accepted) {
          throw new Error(
            "This device request has already accepted a statement",
          );
        }
        const copy = statement.slice();
        hostStatement(copy, key, principal, [scope], now(), server);
        accepted = true;
        try {
          const device = new DeviceIdentity(
            key,
            copy,
            principal,
            now,
            storage,
          );
          await storeDevice(storage, { principal, ...stored, chain: [copy] });
          return device;
        } finally {
          eraseSeed(stored);
        }
      },
    };
  }

  /**
   * Stores the device key and signed link after optional server enrollment.
   * The link names `server`, the identity of the deployment it is made for.
   * Where the browser cannot hold the key, the link lasts at most 7 days.
   * Only the enrollment handshake carries the issuer's signed personal genesis.
   */
  static async link(
    storage: StoragePort,
    prompt: RootPrompt,
    server: string,
    expiration: bigint | { lifetimeMs: bigint },
    record: RecordStatement,
    now = () => BigInt(Date.now()),
    enrollment?: {
      open(device: DeviceIdentity): Promise<void>;
    },
  ) {
    const { key, stored } = await newDeviceKey();
    try {
      const root = await prompt();
      const notBefore = now();
      const requested = typeof expiration === "bigint"
        ? expiration
        : notBefore + expiration.lifetimeMs;
      const lifetime = longestLifetime(key);
      const longest = lifetime && notBefore + lifetime;
      const link = issueDelegation(root, {
        delegate: key.did,
        server,
        kind: "represents",
        scope: deviceScope,
        notBefore,
        expires: longest !== undefined && longest < requested
          ? longest
          : requested,
      });
      const statement = encodeDelegation(link);
      const device = new DeviceIdentity(
        key,
        statement,
        link.issuer,
        now,
        storage,
      );
      if (enrollment) {
        // Discovery can refresh while the channel opens. Its signed
        // description determines which lineage the issuer signs.
        device.#home = (homeRoot) =>
          encodeSpaceMessage({
            kind: "create",
            requestId: 1,
            genesis: signGenesis(root, root.did, homeRoot),
          });
        try {
          await enrollment.open(device);
        } finally {
          device.#home = undefined;
        }
      }
      await record("record-delegation", statement.slice());
      await storeDevice(storage, {
        principal: link.issuer,
        ...stored,
        chain: [statement],
      });
      return device;
    } finally {
      eraseSeed(stored);
    }
  }

  /**
   * Forgets every copy so a future restore cannot recreate the link, and every
   * plan that the device kept.
   */
  static async unlink(storage: StoragePort) {
    storage.removeItem(seedKey);
    await updateDevice(storage, () => undefined);
  }

  /**
   * Verifies the signed link before migrating a local storage record. A saved
   * seed is replaced by its key where the browser can hold that, under the
   * same identifier, so the link still holds. The device then moves away from
   * where an older build looks for it, so that such a build asks the person to
   * sign in.
   *
   * @param server The identity of the deployment the page connects to, where
   *   it knows it.
   * @returns The device, or `undefined` where no link is saved, the saved
   *   link has expired or is for another server than `server`, or its
   *   statement is not one a server takes. The last is forgotten, so the host
   *   starts again with a new key. The plans that an expired link kept are
   *   removed.
   */
  static async restore(
    storage: StoragePort,
    now = () => BigInt(Date.now()),
    server?: string,
  ) {
    const records = await binaryRecords(storage).readAll(deviceKeys);
    const saved = storedDevice(records);
    const text = storage.getItem(seedKey);
    if (saved === undefined && text === null) {
      // An older build signed out, which leaves the held key to erase.
      if (records[1] !== undefined) {
        await tryUpdateDevice(storage, (current) => current);
      }
      return;
    }
    const data: unknown = saved === undefined ? JSON.parse(text!) : saved;
    if (
      !isPlainObject(data) || typeof data.principal !== "string" ||
      !Array.isArray(data.chain) || data.chain.length !== 1
    ) {
      throw new Error("Invalid stored device");
    }
    const statement = saved === undefined && typeof data.chain[0] === "string"
      ? Uint8Array.fromBase64(data.chain[0])
      : data.chain[0];
    if (!recordBytes(statement)) throw new Error("Invalid stored device");
    const { key, stored, seed } = await restoreDeviceKey(
      saved === undefined && typeof data.deviceSeed === "string"
        ? { deviceSeed: Uint8Array.fromHex(data.deviceSeed) }
        : data,
    );
    try {
      let link;
      try {
        link = decodeDelegation(statement);
      } catch { /* A build with another statement format saved this link. */ }
      if (!link || link.server === undefined) {
        // No server accepts it, and it may not read as expired.
        await DeviceIdentity.unlink(storage);
        return;
      }
      // Another tab can have linked the device again, renewed its link, or
      // moved it.
      const { did } = key;
      const move = () =>
        tryUpdateDevice(storage, (current) => {
          if (current === undefined && saved === undefined) {
            return { principal: data.principal, ...stored, chain: [statement] };
          }
          if (!namesKey(current, did)) return current;
          const { deviceSeed: _, ...rest } = current;
          return "deviceKey" in current ? rest : { ...rest, ...stored };
        });
      if (link.expires !== undefined && link.expires <= now()) {
        if (text !== null) storage.removeItem(seedKey);
        // An older build cannot read a held key, even one with an expired link.
        if (saved === records[0] && "deviceKey" in data) await move();
        try {
          await forgetPlans(storage, {
            keys: deviceKeys,
            holds(records) {
              const current = storedDevice(records);
              if (current === undefined) return saved === undefined;
              const active = storedLink(current);
              return active?.delegate === did &&
                active.expires === link.expires;
            },
          });
        } catch (error) {
          // The next opening finds the expired link again.
          console.error("Could not remove the kept plans", error);
        }
        return;
      }
      const device = new DeviceIdentity(
        key,
        statement,
        data.principal,
        now,
        storage,
      );
      const moves = saved === undefined ||
        saved === records[0] && "deviceKey" in stored;
      if ((!moves || await move()) && text !== null) {
        storage.removeItem(seedKey);
      }
      return server === undefined || link.server === server
        ? device
        : undefined;
    } finally {
      seed?.fill(0);
    }
  }
}
