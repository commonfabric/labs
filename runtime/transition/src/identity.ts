/** Validates the deciding service's frozen binding records before use. */

import { join } from "@std/path";
// deno-lint-ignore no-import-prefix no-external-import -- Uses the Ed25519 implementation pinned by identity.
import { Point } from "npm:@noble/ed25519@^3.1.0";

import { sha256 } from "@commonfabric/content-hash";
import {
  decodeDelegation,
  isCanonicalEd25519DID,
  verifyDelegation,
} from "@commonfabric/identity";

import { didToBytes } from "../../../base/identity/src/ed25519/utils.ts";
import {
  createProfile,
  decodeDelegation as decodeControl,
  didFromPublicKey,
  verifyControl,
} from "../../row-client/src/identity/mod.ts";

/** Current pre-cutover record exported by the principal's Home memory service. */
export interface Binding {
  legacy: string;
  publicKey: string;
  mldsa65Did: string;
  signature: string;
  bytes?: string;
}

/** Root delegations and bindings come from the operator's trusted inventory. */
export interface Records {
  bindings?: readonly Binding[];
  profiles?: readonly { legacy: string; root: string }[];
  controls?: string;
}

/** Only a verified entry has a destination principal. */
export type TransitionIdentity =
  | { legacy: string; did: string; control?: string }
  | {
    legacy: string;
    reason:
      | "invalid-binding"
      | "unbound"
      | "conflicting-records"
      | "invalid-profile";
  };

/** Requires canonical non-small-order points before native Ed25519 verification. */
async function verifyBinding(record: Binding) {
  const { legacy, publicKey, mldsa65Did, signature } = record;
  if (
    !isCanonicalEd25519DID(legacy) || signature.length !== 128 ||
    publicKey.length !== 3904
  ) return;
  const did = didFromPublicKey(Uint8Array.fromHex(publicKey));
  if (did !== mldsa65Did) return;
  const message = new TextEncoder().encode(
    "commonfabric/identity/binding\n" + legacy + "\n" + did,
  );
  if (record.bytes !== undefined && record.bytes !== message.toHex()) return;
  const proof = Uint8Array.fromHex(signature);
  const commitment = Point.fromBytes(proof.subarray(0, 32));
  if (
    commitment.isSmallOrder() ||
    commitment.toBytes().toHex() !== signature.slice(0, 64)
  ) return;
  const key = await crypto.subtle.importKey(
    "raw",
    didToBytes(legacy).slice(),
    "Ed25519",
    false,
    ["verify"],
  );
  if (await crypto.subtle.verify("Ed25519", key, proof, message)) return did;
}

/**
 * A random profile key lives only inside createProfile. Retries reuse the
 * recorded public statement for this verified root and controller.
 */
async function profileControl(
  directory: string,
  root: string,
  controller: string,
  readOnly: boolean,
) {
  const name = sha256(
    new TextEncoder().encode(root.toLowerCase() + "\n" + controller),
  )
    .toHex();
  const file = join(directory, name + ".control");
  let bytes;
  try {
    bytes = await Deno.readFile(file);
  } catch (error) {
    if (readOnly || !(error instanceof Deno.errors.NotFound)) throw error;
    await createProfile(
      controller,
      0n,
      (statement) =>
        Deno.writeFile(file, statement, { createNew: true, mode: 0o600 }),
    );
    bytes = await Deno.readFile(file);
  }
  const statement = decodeControl(bytes);
  if (
    statement.delegate !== controller ||
    !verifyControl(statement, statement.issuer, 0n)
  ) throw new Error("Invalid stored profile control");
  return { did: statement.issuer, control: bytes.toHex() };
}

/** Resolves profiles only through a verified person and a full Home root grant. */
export async function transitionIdentities(
  records: Records,
  principals: Iterable<string> = [],
  { readOnly = false } = {},
) {
  const result = new Map<string, TransitionIdentity>();
  const profiles = records.profiles ?? [];
  const bindings = records.bindings ?? [];
  const seen = new Set<string>();
  for (const { legacy } of [...bindings, ...profiles]) {
    if (seen.has(legacy)) {
      result.set(legacy, { legacy, reason: "conflicting-records" });
    }
    seen.add(legacy);
  }
  for (const binding of bindings) {
    const { legacy } = binding;
    if (result.has(legacy)) continue;
    let did;
    try {
      did = await verifyBinding(binding);
    } catch { /* Malformed key or point. */ }
    result.set(
      legacy,
      did ? { legacy, did } : { legacy, reason: "invalid-binding" },
    );
  }
  const persons = new Map(result);
  for (const { legacy, root } of profiles) {
    if (result.has(legacy)) continue;
    let controller;
    try {
      const delegation = await decodeDelegation(Uint8Array.fromHex(root));
      await verifyDelegation(delegation);
      const { iss, sub, cmd, aud, exp, nbf, pol } = delegation.payload;
      if (
        iss !== legacy || sub !== legacy || cmd !== "/memory" || exp !== null ||
        nbf !== undefined || pol.length !== 0
      ) throw new Error("Invalid profile root");
      controller = persons.get(aud);
      if (!controller && !seen.has(aud)) {
        result.set(aud, { legacy: aud, reason: "unbound" });
      }
    } catch {
      result.set(legacy, { legacy, reason: "invalid-profile" });
      continue;
    }
    if (!controller || !("did" in controller)) {
      result.set(legacy, { legacy, reason: "unbound" });
      continue;
    }
    if (!records.controls) {
      throw new Error(
        "A private control statement directory is required for profiles",
      );
    }
    result.set(legacy, {
      legacy,
      ...await profileControl(records.controls, root, controller.did, readOnly),
    });
  }
  for (const legacy of principals) {
    if (legacy !== "*" && !result.has(legacy)) {
      result.set(legacy, { legacy, reason: "unbound" });
    }
  }
  return result;
}
