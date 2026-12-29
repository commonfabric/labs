/** Checks the public CRAB, address and principal corpora in their original formats. */

import { assertEquals, assertThrows } from "@std/assert";

import addresses from "../../core/abi/vectors/addresses.json" with {
  type: "json",
};
import messages from "../../core/abi/vectors/messages.json" with {
  type: "json",
};
import delegations from "../../core/identity/tests/vectors/delegations.json" with {
  type: "json",
};
import identity from "../../core/identity/tests/vectors/hybrid-identity.json" with {
  type: "json",
};
import {
  encodeAddressComponent,
  formatAddress,
  parseAddressLenient,
  parseAddressStrict,
} from "../src/address/mod.ts";
import {
  decodeDelegation,
  decodeRevocation,
  decodeScope,
  delegationBytes,
  deriveChildSeed,
  deriveSecret,
  deriveXi,
  didPeer2,
  encodeDelegation,
  encodeRevocation,
  parseDid,
  PUBLIC_KEY_LENGTH,
  revokes,
  SIGNATURE_LENGTH,
  SigningKey,
  verifyChain,
  verifyControl,
  verifyRevocation,
  verifySignature,
} from "../src/identity/mod.ts";
import {
  type Bytes,
  COSE_KEY_ITEM_LENGTH,
  coseRecord,
  coseSign1WithLength,
  coseToBeSigned,
  decodeClientMessage,
  decodeControl,
  decodeDescription,
  decodeOutcomeQuery,
  decodeResolution,
  decodeRows,
  decodeServerMessage,
  decodeSettled,
  encodeControl,
  encodeDescription,
  encodeMessage,
  encodeOutcomeQuery,
  encodeResolution,
  encodeSettled,
  readCoseRecord,
} from "../src/protocol/mod.ts";

/** Shared inputs for clients that supply their own decoders. */
export const vectors = { messages, addresses, delegations, identity };

/** Decodes by wire tag and checks direction independently of the expected value. */
function packet(bytes: Bytes, direction?: string) {
  const tag = bytes[5];
  if (tag >= 13 && tag <= 19) {
    const m = decodeControl(bytes);
    if (
      (m.kind === "open" || m.kind === "renew") !== (direction === "client")
    ) {
      throw new TypeError("Wrong control direction");
    }
    return [m, encodeControl(m)] as const;
  }
  if (tag === 20 || tag === 21) {
    const m = decodeResolution(bytes);
    return [m, encodeResolution(m)] as const;
  }
  if (tag === 22 || tag === 23) {
    const m = decodeDescription(bytes);
    return [m, encodeDescription(m)] as const;
  }
  if (tag === 24) {
    const m = decodeOutcomeQuery(bytes);
    return [m, encodeOutcomeQuery(m)] as const;
  }
  if (tag === 25) {
    const m = decodeSettled(bytes);
    return [m, encodeSettled(m)] as const;
  }
  const m = direction === "server"
    ? decodeServerMessage(bytes)
    : decodeClientMessage(bytes);
  return [m, m.kind === "unknown" ? undefined : encodeMessage(m)] as const;
}

/** Converts binary fields, maps and wide integers to the corpus vocabulary. */
function json(value: unknown) {
  return JSON.parse(JSON.stringify(value, (_, v) => {
    if (v instanceof Map) return Object.fromEntries(v);
    if (v instanceof Uint8Array) return v.toHex();
    return typeof v === "bigint" ? String(v) : v;
  }));
}

/** Checks both semantic values and canonical bytes after skipping extensions. */
function checkMessage(
  v: { hex: string; direction?: string; value: unknown; canonical?: string },
) {
  const [m, canonical] = packet(Uint8Array.fromHex(v.hex), v.direction);
  assertEquals(json(m), v.value);
  if (m.kind !== "unknown") {
    assertEquals(canonical?.toHex(), v.canonical ?? v.hex);
  }
}

/** Counts each named case once, plus the two deliveries sharing one interface. */
function checkMessages() {
  let count = 0;
  for (
    const group of [
      messages,
      messages.reads,
      messages.resolution,
      messages.outcomes,
    ]
  ) {
    // This client refuses a message with a number that it does not know.
    const unknown = "unknown" in group ? group.unknown : [];
    for (const v of unknown) {
      const direction = "direction" in v ? v.direction : undefined;
      assertThrows(() => packet(Uint8Array.fromHex(v.hex), direction));
      count++;
    }
    for (const v of [...group.accepted, ...group.skipped]) {
      checkMessage(v);
      if ("after" in v) {
        const next = group.accepted.find((item) => item.value.kind === v.after);
        if (!next) throw new Error("Missing envelope after a skip");
        checkMessage(next);
      }
      count++;
    }
    for (const v of group.refused) {
      const prefix = Uint8Array.fromHex(v.hex);
      const data = new Uint8Array(
        prefix.length + ("zeroBytes" in v ? v.zeroBytes ?? 0 : 0),
      );
      data.set(prefix);
      assertThrows(
        () => packet(data, "direction" in v ? v.direction : undefined),
        Error,
        undefined,
        v.name,
      );
      count++;
    }
  }
  const delivery = messages.reads.delivery;
  const description = decodeDescription(Uint8Array.fromHex(delivery.interface));
  if (description.kind !== "described") {
    throw new Error("Expected row interface");
  }
  for (const kind of ["first", "frame"] as const) {
    const m = decodeServerMessage(Uint8Array.fromHex(delivery[kind]));
    if (m.kind !== kind) throw new Error("Unexpected row delivery");
    const rows = decodeRows(m, 1, description);
    assertEquals(rows.view, 0);
    assertEquals(
      rows.edits.flatMap((e) =>
        e.kind === "update" ? [e.fields.get(0)?.value] : []
      ),
      [{ kind: "int", value: kind === "first" ? 0n : 7n }],
    );
    count++;
  }
  return count;
}

/** Checks strict storage, lenient input and the encoded product link. */
function checkAddresses() {
  for (const v of addresses) {
    const base = v.base === undefined ? undefined : parseAddressStrict(v.base);
    assertEquals(v.mode, base ? "lenient" : "strict");
    const parse = () =>
      base ? parseAddressLenient(v.input, base) : parseAddressStrict(v.input);
    if (v.refusal !== undefined) {
      assertThrows(parse, TypeError, v.refusal);
    } else {
      const parts = parse();
      assertEquals(json(parts), v.parts);
      assertEquals(formatAddress(parts), v.canonical);
      assertEquals(parseAddressStrict(formatAddress(parts)), parts);
      assertEquals(encodeAddressComponent(parts), v.component);
    }
  }
  return addresses.length;
}

/** Applies the case's single mutation to a fresh copy of the named statement. */
function statement(
  table: Record<string, string>,
  name: string,
  change?: string,
) {
  const original = table[name];
  if (!original) throw new Error("Unknown statement fixture");
  const data = Uint8Array.fromHex(original);
  switch (change) {
    case undefined:
      return data;
    case "tampered":
      // The last byte of the signature, which the key's byte string
      // follows.
      data[data.length - COSE_KEY_ITEM_LENGTH - 1] ^= 1;
      return data;
    case "trailing":
      return Uint8Array.fromHex(original + "00");
    case "truncated":
      return data.slice(0, -1);
    default: {
      const proofs: Record<string, string> = delegations.proof;
      const legacy = change.startsWith("legacy");
      const proof = proofs[legacy ? change.slice(6) : change];
      if (!proof) throw new Error("Unknown proof fixture");
      const other = Uint8Array.fromHex(proof);
      if (legacy) return other;
      const { payload } = readCoseRecord(data);
      if (other.length === SIGNATURE_LENGTH + PUBLIC_KEY_LENGTH) {
        // Another signature and key take the record's places.
        return coseRecord(
          payload,
          other.subarray(0, SIGNATURE_LENGTH),
          other.subarray(SIGNATURE_LENGTH),
        );
      }
      // A proof of another form follows the payload as it is.
      const end = coseSign1WithLength(payload.length) - 3 - SIGNATURE_LENGTH;
      return Uint8Array.of(...data.subarray(0, end), ...other);
    }
  }
}

/** Returns the actor authorized by the chain at the case's clock position. */
function actor(v: typeof delegations.cases[number]) {
  const { keys, links, records } = delegations;
  const time = BigInt(v.time ?? 200);
  const chain = v.chain.map((name) =>
    decodeDelegation(statement(links, name, v.change))
  );
  const scope = v.scope === undefined
    ? undefined
    : decodeScope(Uint8Array.fromHex(v.scope));
  if (v.record) {
    const record = decodeRevocation(statement(records, v.record, v.change));
    return verifyRevocation(record, chain, time, () => false)
      ? record.issuer
      : null;
  }
  const revoked = v.revoked && decodeRevocation(statement(records, v.revoked));
  if (revoked && !verifyRevocation(revoked, [], time, () => false)) return null;
  if (
    v.profile !== undefined && !verifyControl(chain[0], keys[v.profile], time)
  ) return null;
  const result = verifyChain(
    chain,
    keys[v.signer],
    scope,
    time,
    (link) => !!revoked && revokes(revoked, link),
  );
  assertEquals(result.issuer, keys[0]);
  assertEquals(result.actsFor, chain.some((link) => link.kind === "acts-for"));
  return result.principal;
}

/** Checks verdicts and reproduces the canonical delegation proofs. */
function checkDelegations() {
  for (const v of delegations.cases) {
    let actual = null;
    try {
      actual = actor(v);
    } catch (error) {
      if (!(error instanceof TypeError || error instanceof RangeError)) {
        throw error;
      }
    }
    assertEquals(
      actual,
      v.actor === null ? null : delegations.keys[v.actor],
      v.name,
    );
  }
  for (const [name, hex] of Object.entries(delegations.links)) {
    const bytes = Uint8Array.fromHex(hex);
    if (name.startsWith("perpetual")) {
      assertThrows(() => decodeDelegation(bytes), TypeError);
      continue;
    }
    const link = decodeDelegation(bytes);
    assertEquals(encodeDelegation(link), bytes);
    const key = new SigningKey(
      new Uint8Array(32).fill(delegations.keys.indexOf(link.issuer) + 1),
    );
    assertEquals(link.issuerKey, key.publicKey);
    assertEquals(
      key.sign(coseToBeSigned(delegationBytes(link)), true),
      link.signature,
    );
  }
  for (const hex of Object.values(delegations.records)) {
    assertEquals(
      encodeRevocation(decodeRevocation(Uint8Array.fromHex(hex))).toHex(),
      hex,
    );
  }
  return delegations.cases.length;
}

/** The UTF-8 bytes that open every payload in the reserved namespace. */
const reservedPrefix = new TextEncoder().encode("commonfabric/identity/");

/** Checks key derivation, identifiers, detached signatures and reserved statements. */
function checkIdentity() {
  for (const v of identity.seeds) {
    const seed = Uint8Array.fromHex(v.seed);
    const key = new SigningKey(seed);
    assertEquals(deriveXi(seed).toHex(), v.mldsa65Xi);
    assertEquals(deriveChildSeed(seed, v.child.name).toHex(), v.child.seed);
    assertEquals(deriveSecret(seed, v.secret.label).toHex(), v.secret.value);
    assertEquals(key.did, v.mldsa65Did);
    const pub = key.publicKey;
    assertEquals(pub.toHex(), v.publicKey);
    assertEquals(didPeer2(pub), v.didPeer2);
    assertEquals(parseDid(v.didPeer2), undefined);
  }
  const key = new SigningKey(Uint8Array.fromHex(identity.seeds[0].seed));
  const reserved = new TextEncoder().encode("commonfabric/identity/statement");
  assertThrows(
    () => key.sign(reserved),
    Error,
    "Unsupported identity statement",
  );
  for (const v of identity.signatures) {
    const bytes = Uint8Array.fromHex(v.payload);
    const proof = Uint8Array.fromHex(v.signature);
    // The specification signs in the context of the signer's identifier. The
    // row protocol signs under the empty context, so of the specification's
    // proofs it accepts the one made that way and no other.
    // A vector's proof is a key and then a signature.
    // The signer refuses a payload in the reserved namespace.
    const valid = !reservedPrefix.every((byte, index) =>
      bytes[index] === byte
    ) &&
      key.publicKey.toHex() + key.sign(bytes, true).toHex() === v.signature;
    const signer = verifySignature(
      proof.subarray(0, PUBLIC_KEY_LENGTH),
      bytes,
      proof.subarray(PUBLIC_KEY_LENGTH),
    );
    assertEquals(
      signer !== undefined && signer === v.principal,
      valid,
      v.comment,
    );
  }
  return identity.seeds.length + 1 + identity.signatures.length;
}

/** Offline checks return the number of verified cases or throw on disagreement. */
export const vectorChecks = {
  messages: checkMessages,
  addresses: checkAddresses,
  delegations: checkDelegations,
  identity: checkIdentity,
};
