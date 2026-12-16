/** Device credentials and the signing operations available to a row shell. */

import { binaryRecords, recordBytes } from "@commonfabric/row-client/host";
import { isPlainObject } from "@commonfabric/js-values/types";
import {
  type Bytes,
  type Challenge,
  type CoreSupport,
  type Genesis,
  genesisSigningBytes,
  type Open,
  type ReviewedVerb,
  type SpaceReply,
  type SpaceRequest,
  spaceReviewEvidence,
  spaceReviewSigningBytes,
  type Welcome,
} from "@commonfabric/row-client/protocol";

import { RowDriver } from "../../../row-client/src/driver/mod.ts";
import {
  decodeDelegation,
  didFromDigest,
  encodeDelegation,
  encodeRevocation,
  encodeScope,
  fullScope,
  issueDelegation,
  parseDid,
  type Scope,
  SigningKey,
  signRevocation,
  verifyChain,
  verifyDelegation,
  verifyPrincipalSignature,
} from "../../../row-client/src/identity/mod.ts";
import {
  confirmAction,
  type Review,
} from "../../../row-client/src/trusted/review.ts";
import { confirmInShell } from "./confirmation.ts";
import { signingKeyFromSeed } from "./recovery-phrase.ts";

/** Converts an authenticated space or principal DID to its wire digest. */
export function spaceDigest(did: string) {
  const bytes = parseDid(did);
  if (!bytes) throw new Error("Invalid space DID");
  return bytes.toHex();
}

export { didFromDigest, RowDriver };

/** Creates a new key for a space, retaining only its signed genesis. */
export function newSpace(principal: string, root?: string) {
  const key = new SigningKey();
  const genesis = {
    ...(root ? { root } : {}),
    space: spaceDigest(key.did),
    firstOwner: spaceDigest(principal),
    createdAtMs: BigInt(Date.now()),
  };
  return {
    ...genesis,
    signature: key.sign(genesisSigningBytes(genesis)).toHex(),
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

/** Encodes the fixed-width nonce and the domain of a deployment handshake. */
function challengeBytes(
  kind: "open" | "welcome" | "renew",
  nonce: Bytes,
  suffix = "",
) {
  if (nonce.length !== 16) throw new Error("Invalid session nonce");
  return Uint8Array.of(
    ...utf8.encode("cf-row/" + kind + "\0"),
    ...nonce,
    ...utf8.encode(suffix),
  );
}

/** Returns a host's proof payload bound to one shell, origin and space. */
export function hostProofBytes(
  challenge: string,
  origin: string,
  space: string,
) {
  return utf8.encode(
    "cf-row/host\0" + JSON.stringify([challenge, origin, space]),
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
) {
  const link = decodeDelegation(statement);
  const { expires } = link;
  const problem = link.kind !== "represents"
    ? "is not a `represents` delegation"
    : link.delegate !== key.did
    ? "names another device key"
    : link.issuer !== principal || principal === key.did
    ? "is not from the expected principal"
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

  /** The clock that tests the statement's times. */
  now?: () => bigint;
}

/**
 * A key this page made for a host to delegate to. The host reads `did`, has
 * a `represents` statement signed for it wherever the person's key is, and
 * passes the statement to `accept`. `DeviceIdentity.request` makes one.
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
   * delegation from `principal` to this key with the expected scope, or when
   * this request has already accepted one.
   */
  accept(
    statement: Bytes,
    principal: string,
    options?: AcceptOptions,
  ): Promise<DeviceIdentity>;
}

/** Loads and verifies a single device link before using its key. */
export class DeviceIdentity {
  readonly #key: SigningKey;
  readonly #principal: string;
  readonly #storage?: StoragePort;
  readonly #renewed = new Set<() => void>();
  #statement: Bytes;
  #scope: Scope;
  #expires: bigint;
  #now: () => bigint;

  private constructor(
    key: SigningKey,
    statement: Bytes,
    principal: string,
    now: () => bigint,
    storage?: StoragePort,
  ) {
    const link = decodeDelegation(statement);
    if (
      link.kind !== "represents" || link.expires === undefined ||
      link.issuer !== principal || principal === key.did
    ) throw new Error("Invalid device identity");
    verifyChain([link], key.did, undefined, now(), () => false);
    this.#scope = link.scope;
    this.#expires = link.expires;
    this.#now = now;
    this.#key = key;
    this.#statement = statement;
    this.#principal = principal;
    this.#storage = storage;
  }

  /** Public identifier of the person represented by this device. */
  get principal() {
    return this.#principal;
  }

  /** The device key's identifier, which a renewal names as its delegate. */
  get did() {
    return this.#key.did;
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
   * with the same scope, and expire later. A session open under the old
   * statement keeps it, and the server ends that session when the old
   * statement expires, so every listener `onRenewed` registered is told to
   * open its sessions again under the new one.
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
    );
    if (expires <= this.#expires) {
      throw new Error("The device delegation does not expire later");
    }
    // Of two renewals in flight, the one that expires later is kept.
    const did = this.#key.did;
    const earlier = ({ chain }: Record<string, unknown>) => {
      if (!Array.isArray(chain) || !recordBytes(chain[0])) return false;
      const saved = decodeDelegation(chain[0]);
      return saved.delegate === did && saved.expires !== undefined &&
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

  /** Binds an authenticated socket without exposing the device signing key. */
  driver(socket: WebSocket, did: string) {
    return RowDriver.directory(socket, spaceDigest(did), this.#key);
  }

  /** Issues a signed open and checks the reply against its client nonce. */
  open(
    server: URL,
    identity: string,
    challenge: Challenge,
    core?: CoreSupport,
    understands: readonly string[] = ["base"],
  ) {
    if (identity !== challenge.identity || !parseDid(identity)) {
      throw new Error("Unexpected deployment");
    }
    const started = performance.now();
    const serverTime = challenge.time;
    const clientNonce = crypto.getRandomValues(new Uint8Array(16));
    const message: Open = {
      kind: "open",
      ...(core
        ? { clientKind: "engine" as const, core }
        : { clientKind: "row" as const }),
      understands,
      requires: ["base"],
      clientNonce: clientNonce.slice(),
      signingKey: this.#key.did,
      signature: this.#key.sign(
        challengeBytes("open", challenge.nonce, identity + server.host),
      ),
      chain: [this.#statement.slice()],
    };
    let used = false;
    return {
      message,
      accept: (welcome: Welcome) => {
        if (
          used || welcome.principal !== this.#principal ||
          !verifyPrincipalSignature(
            identity,
            challengeBytes("welcome", clientNonce, this.#principal),
            welcome.serverSignature,
          )
        ) {
          throw new Error("Invalid device session");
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
      signature: this.#key.sign(challengeBytes("renew", nonce)),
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
      delegate: string;
      space: string;
      proof: Bytes;
      lifetimeMs: bigint;
    },
    prompt: RootPrompt,
    record: RecordStatement,
  ) {
    const { origin, challenge, delegate, space, proof, lifetimeMs } = request;
    if (
      !parseDid(space) || delegate === this.#key.did ||
      delegate === this.#principal ||
      !verifyPrincipalSignature(
        delegate,
        hostProofBytes(challenge, origin, space),
        proof,
      ) ||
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
        notBefore,
        expires: notBefore + lifetimeMs,
        scope: { spaces: [space], role: "reader", verbs: [], further: false },
      }));
    });
    await record("record-delegation", statement.slice());
    return statement;
  }

  /** Obtains a template challenge through the authenticated session. */
  async reviewPattern(fetchReview: () => Promise<Review>) {
    return await confirmAction(
      await fetchReview(),
      this.#key,
      () => Number(this.#now()),
    );
  }

  /** Binds the trusted disclosure to the frozen argument bytes and server nonce. */
  async reviewSpace(
    action: {
      space: string;
      verbId: ReviewedVerb;
      arguments: Bytes;
      requestId: number;
    },
    describe: (verb: ReviewedVerb, args: Bytes) => string,
    exchange: (
      request: Extract<SpaceRequest, { kind: "review" }>,
    ) => Promise<SpaceReply>,
  ) {
    const [proof] = await this.reviewBatch(
      [action],
      "Confirm space action — " + actions[action.verbId],
      action.space + "\n" + describe(action.verbId, action.arguments.slice()),
      exchange,
    );
    return proof;
  }

  /** A single trusted gesture can cover several separately challenged grants. */
  async reviewBatch(
    actions: readonly {
      space: string;
      verbId: ReviewedVerb;
      requestId: number;
      arguments: Bytes;
    }[],
    title: string,
    details: string,
    exchange: (
      request: Extract<SpaceRequest, { kind: "review" }>,
    ) => Promise<SpaceReply>,
    genesis?: Genesis,
  ) {
    if (!details.trim()) throw new Error("Missing review details");
    const frozen = actions.map((action) => ({
      ...action,
      arguments: action.arguments.slice(),
    }));
    const challenges = [];
    const nonces = new Set<string>();
    for (const action of frozen) {
      const { space, verbId, requestId } = action;
      const reply = await exchange({
        kind: "review",
        space,
        verbId,
        requestId,
        ...(genesis && { genesis }),
      });
      if (
        reply.kind !== "nonce" || reply.requestId !== requestId ||
        reply.expiresAtMs <= this.#now() || nonces.has(reply.nonce)
      ) {
        throw new Error("Invalid review challenge");
      }
      nonces.add(reply.nonce);
      challenges.push({
        action,
        nonce: reply.nonce,
        expiresAtMs: reply.expiresAtMs,
      });
    }
    const gestureTimeMs = await confirmInShell(
      title,
      details,
      () => this.#now(),
    );
    return challenges.map(({ action, nonce, expiresAtMs }) => {
      if (gestureTimeMs >= expiresAtMs) throw new Error("Review expired");
      const { space, verbId, arguments: args } = action;
      const signed = spaceReviewSigningBytes({
        space,
        verbId,
        arguments: args,
        nonce,
        gestureTimeMs,
        surface: "shell",
      });
      return {
        space,
        handler: verbId,
        arguments: args,
        evidence: spaceReviewEvidence(signed, this.#key.sign(signed)),
      };
    });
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
        { scope = fullScope, now = () => BigInt(Date.now()) } = {},
      ) {
        if (accepted) {
          throw new Error(
            "This device request has already accepted a statement",
          );
        }
        const copy = statement.slice();
        hostStatement(copy, key, principal, scope, now());
        accepted = true;
        try {
          const device = new DeviceIdentity(
            key,
            copy,
            principal,
            now,
            storage,
          );
          await binaryRecords(storage).write(storageKey, {
            principal,
            deviceSeed: seed,
            chain: [copy],
          });
          storage.removeItem(storageKey);
          return device;
        } finally {
          seed.fill(0);
        }
      },
    };
  }

  /** Stores the device's private seed and one public, signed link. */
  static async link(
    storage: StoragePort,
    prompt: RootPrompt,
    expires: bigint,
    record: RecordStatement,
    now = () => BigInt(Date.now()),
  ) {
    const seed = crypto.getRandomValues(new Uint8Array(32));
    try {
      const key = new SigningKey(seed);
      const link = issueDelegation(await prompt(), {
        delegate: key.did,
        kind: "represents",
        scope: fullScope,
        notBefore: now(),
        expires,
      });
      const statement = encodeDelegation(link);
      const device = new DeviceIdentity(
        key,
        statement,
        link.issuer,
        now,
        storage,
      );
      await record("record-delegation", statement.slice());
      await binaryRecords(storage).write(storageKey, {
        principal: link.issuer,
        deviceSeed: seed,
        chain: [statement],
      });
      storage.removeItem(storageKey);
      return device;
    } finally {
      seed.fill(0);
    }
  }

  /** Forgets both copies so a future restore cannot recreate the link. */
  static async unlink(storage: StoragePort) {
    storage.removeItem(storageKey);
    await binaryRecords(storage).write(storageKey, undefined);
  }

  /** Verifies the signed link before migrating a local storage record. */
  static async restore(storage: StoragePort, now = () => BigInt(Date.now())) {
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
      const { expires } = decodeDelegation(statement);
      if (expires !== undefined && expires <= now()) {
        if (text !== null) storage.removeItem(storageKey);
        return;
      }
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
