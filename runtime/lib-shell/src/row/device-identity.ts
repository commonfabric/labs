/** Device credentials and the signing operations available to a row shell. */

import {
  binaryRecords,
  forgetPlans,
  KeptPlans,
  preparePlans,
  recordBytes,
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

const storageKey = "cf.row.device.v1";
const actions = {
  1: "Grant",
  2: "Revoke",
  4: "Delete",
  5: "Invite",
  6: "Recover",
} as const;
const utf8 = new TextEncoder();

type StoragePort = Pick<Storage, "getItem" | "removeItem">;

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
 * Checks every part of a `represents` statement for `key` that another
 * program signed, and returns it decoded.
 *
 * @throws Error naming the first part that does not hold.
 */
function hostStatement(
  statement: Bytes,
  key: SigningKey,
  principal: string,
  scope: Scope,
  time: bigint,
  server?: string,
) {
  const link = decodeDelegation(statement);
  const { expires } = link;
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
    : encodeScope(link.scope).toHex() !== encodeScope(scope).toHex()
    ? "has another scope"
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
  /** The scope the host was asked for. It defaults to the full scope. */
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
   * Verifies `statement` in full and stores the device with it, for
   * `DeviceIdentity.restore` after a reload. The page tests the times
   * against its own clock, so a host gives `notBefore` a margin for the
   * difference between its clock and the page's.
   *
   * @throws Error when the statement is not a current `represents`
   * delegation from `principal` to this key with the expected scope, when it
   * names no server or another than the page connects to, or when this
   * request has already accepted one.
   */
  accept(
    statement: Bytes,
    principal: string,
    options?: AcceptOptions,
  ): Promise<DeviceIdentity>;
}

/** Returns the delegation in a stored device record, or nothing in any other. */
function storedLink(record: unknown) {
  if (!isPlainObject(record)) return;
  const { chain } = record;
  if (!Array.isArray(chain) || !recordBytes(chain[0])) return;
  return decodeDelegation(chain[0]);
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
  readonly #key: SigningKey;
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
    key: SigningKey,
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
   * and server with the same scope, and expire later. A session open under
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
    const { expires } = hostStatement(
      copy,
      this.#key,
      this.#principal,
      this.#scope,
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
      await binaryRecords(this.#storage).update(
        storageKey,
        (current) =>
          isPlainObject(current) && earlier(current)
            ? { ...current, chain: [copy] }
            : current,
      );
    }
    if (expires <= this.#expires) return;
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
      key: storageKey,
      holds: (record) => storedLink(record)?.delegate === did,
    });
  }

  /**
   * Starts to read the plans that the device in `storage` kept for the pages
   * of `space`, or of the person's own space without one. `keptPlans()` of the
   * restored device then has them sooner.
   */
  static prepareKeptPlans(storage: object, space?: string): Promise<void> {
    return preparePlans(storage, storageKey, (record) => {
      const person = storedLink(record)?.issuer;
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
  open(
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
    const proof = proveOpen(this.#key, challenge, server.host);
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
  renew(nonce: Bytes) {
    return {
      kind: "renew" as const,
      signature: proveRenewal(this.#key, nonce),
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
      () =>
        encodeRevocation(
          signRevocation(this.#key, this.#principal, copy, [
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
  async #withRoot(prompt: RootPrompt, sign: (key: SigningKey) => Bytes) {
    const key = await prompt();
    if (key.did !== this.#principal) {
      throw new Error("Unexpected root identity");
    }
    return sign(key);
  }

  /**
   * Makes a key for a host to delegate to. The private key never leaves the
   * request or the device it accepts a statement for, and nothing is stored
   * until a statement is accepted. The stored seed is readable by any script
   * of the page's origin, as the shell's own is, so a host serves nothing
   * untrusted from that origin.
   */
  static request(storage: StoragePort): DeviceRequest {
    const seed = crypto.getRandomValues(new Uint8Array(32));
    const key = new SigningKey(seed);
    let accepted = false;
    return {
      did: key.did,
      async accept(
        statement,
        principal,
        { scope = fullScope, server, now = () => BigInt(Date.now()) } = {},
      ) {
        if (accepted) {
          throw new Error(
            "This device request has already accepted a statement",
          );
        }
        const copy = statement.slice();
        hostStatement(copy, key, principal, scope, now(), server);
        accepted = true;
        try {
          const device = new DeviceIdentity(
            key,
            copy,
            principal,
            now,
            storage,
          );
          await forgetPlans(storage, [[storageKey, {
            principal,
            deviceSeed: seed,
            chain: [copy],
          }]]);
          storage.removeItem(storageKey);
          return device;
        } finally {
          seed.fill(0);
        }
      },
    };
  }

  /**
   * Stores the device seed and signed link after optional server enrollment.
   * The link names `server`, the identity of the deployment it is made for.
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
    const seed = crypto.getRandomValues(new Uint8Array(32));
    try {
      const key = new SigningKey(seed);
      const root = await prompt();
      const notBefore = now();
      const link = issueDelegation(root, {
        delegate: key.did,
        server,
        kind: "represents",
        scope: fullScope,
        notBefore,
        expires: typeof expiration === "bigint"
          ? expiration
          : notBefore + expiration.lifetimeMs,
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
      await forgetPlans(storage, [[storageKey, {
        principal: link.issuer,
        deviceSeed: seed,
        chain: [statement],
      }]]);
      storage.removeItem(storageKey);
      return device;
    } finally {
      seed.fill(0);
    }
  }

  /**
   * Forgets both copies so a future restore cannot recreate the link, and
   * every plan that the device kept.
   */
  static async unlink(storage: StoragePort) {
    storage.removeItem(storageKey);
    await forgetPlans(storage, [[storageKey, undefined]]);
  }

  /**
   * Verifies the signed link before migrating a local storage record.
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
    const records = binaryRecords(storage);
    const saved = await records.read(storageKey);
    const text = storage.getItem(storageKey);
    if (saved === undefined && text === null) return;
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
    const seed = saved === undefined && typeof data.deviceSeed === "string"
      ? Uint8Array.fromHex(data.deviceSeed)
      : data.deviceSeed;
    if (
      !recordBytes(seed) || seed.length !== 32 ||
      !recordBytes(statement)
    ) throw new Error("Invalid stored device");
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
      if (link.expires !== undefined && link.expires <= now()) {
        if (text !== null) storage.removeItem(storageKey);
        await forgetPlans(storage);
        return;
      }
      if (server !== undefined && link.server !== server) return;
      const device = new DeviceIdentity(
        new SigningKey(seed),
        statement,
        data.principal,
        now,
        storage,
      );
      if (saved === undefined) {
        await records.update(storageKey, (current) =>
          current ?? {
            principal: data.principal,
            deviceSeed: seed,
            chain: [statement],
          });
      }
      if (text !== null) storage.removeItem(storageKey);
      return device;
    } finally {
      seed.fill(0);
    }
  }
}
