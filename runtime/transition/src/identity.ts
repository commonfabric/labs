/** Validates the deciding service's frozen binding records before use. */

import { join } from "@std/path";

import { sha256 } from "@commonfabric/content-hash";
import {
  bindingStatement,
  decodeDelegation,
  isCanonicalEd25519DID,
  isMldsa65Did,
  verifyDelegation,
  verifySignatureSync,
} from "@commonfabric/identity";

import {
  createProfile,
  decodeDelegation as decodeControl,
  didFromPublicKey,
  encodeDelegation,
  fullScope,
  issueDelegation,
  parseDid,
  SigningKey,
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

/** Current root delegations and bindings read from frozen Home documents. */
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

/** Verifies the frozen Ed25519 statement for the supplied ML-DSA-65 key. */
function verifyBinding(record: Binding) {
  const { legacy, publicKey, mldsa65Did, signature } = record;
  if (
    !isCanonicalEd25519DID(legacy) || signature.length !== 128 ||
    publicKey.length !== 3904
  ) return;
  const did = didFromPublicKey(Uint8Array.fromHex(publicKey));
  if (did !== mldsa65Did || !isMldsa65Did(did)) return;
  const message = bindingStatement(legacy, did);
  if (record.bytes !== undefined && record.bytes !== message.toHex()) return;
  const proof = Uint8Array.fromHex(signature);
  if (verifySignatureSync(legacy, message, proof)) return did;
}

/** Reuses the public statement for a standalone identity lookup. */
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
  return checkedControl(bytes, controller);
}

/** Checks the persisted control against its controller and any known issuer. */
function checkedControl(
  bytes: Uint8Array<ArrayBuffer>,
  controller: string,
  issuer?: string,
) {
  const statement = decodeControl(bytes);
  if (
    statement.delegate !== controller ||
    !verifyControl(statement, issuer ?? statement.issuer, 0n)
  ) throw new Error("Invalid stored profile control");
  return { did: statement.issuer, control: bytes.toHex() };
}

/** Resolves profiles only through a verified person and a full Home root grant. */
export async function transitionIdentities(
  records: Records,
  principals: Iterable<string> = [],
  { readOnly = false } = {},
) {
  return await resolveIdentities(
    records,
    principals,
    (directory, root, did) => profileControl(directory, root, did, readOnly),
  );
}

/**
 * Creates a profile for each verified root in a new deployment. Its key
 * must sign both the control and its Home genesis before disposal (IDENT-11).
 */
export async function deploymentIdentities(
  records: Records,
  principals: Iterable<string>,
) {
  const profiles: SigningKey[] = [];
  const identities = await resolveIdentities(
    records,
    principals,
    async (directory, _root, controller) => {
      const key = new SigningKey();
      const file = join(directory, parseDid(key.did)!.toHex() + ".control");
      const statement = issueDelegation(key, {
        delegate: controller,
        kind: "represents",
        scope: fullScope,
        notBefore: 0n,
      });
      const bytes = encodeDelegation(statement);
      await Deno.writeFile(file, bytes, { createNew: true, mode: 0o600 });
      const stored = await Deno.readFile(file);
      if (
        stored.length !== bytes.length ||
        !stored.every((byte, index) => byte === bytes[index])
      ) throw new Error("Stored profile control differs from the signed bytes");
      const control = checkedControl(stored, controller, key.did);
      profiles.push(key);
      return control;
    },
  );
  return { identities, profiles };
}

/** Issues controls only after checking the root and its controller's binding. */
async function resolveIdentities(
  records: Records,
  principals: Iterable<string>,
  control: (
    directory: string,
    root: string,
    controller: string,
  ) => Promise<{ did: string; control: string }>,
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
      did = verifyBinding(binding);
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
      ...await control(records.controls, root, controller.did),
    });
  }
  for (const legacy of principals) {
    if (legacy !== "*" && !result.has(legacy)) {
      result.set(legacy, { legacy, reason: "unbound" });
    }
  }
  return result;
}
