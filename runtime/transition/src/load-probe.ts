/** Projects current Topic documents into a scratch board with test membership. */

import { join } from "@std/path";
// deno-lint-ignore no-import-prefix no-external-import -- Same SQLite pin as state-inspector.
import { Database } from "jsr:@db/sqlite@0.13.0";

import type { FabricValue } from "@commonfabric/data-model";
import { jsonFromFabricValue } from "@commonfabric/data-model/codecs";
import { ED25519_SIGNATURE_LENGTH, Identity } from "@commonfabric/identity";
import {
  isCfcLabelReference,
  isReadableStoredCfcEnvelope,
  storedCfcEnvelopeEntries,
} from "@commonfabric/memory/v2/cfc-stored-envelope";
import { aclDocId } from "@commonfabric/memory/acl";

import {
  spaceDocumentReader,
  storedSchemaOf,
} from "@commonfabric/state-inspector";

import { SigningKey } from "../../row-client/src/identity/mod.ts";
import { type Declaration, immutable, snapshot } from "./source.ts";
import type { Space } from "./transition.ts";

/** Creates a verifiable binding for an ephemeral rehearsal member. */
async function bind() {
  const mldsa65Seed = crypto.getRandomValues(new Uint8Array(32));
  const key = new SigningKey(mldsa65Seed);
  const person = await Identity.generate({
    mldsa65Seed,
    ed25519Signing: "mldsa65",
  });
  // A bound proof ends with the identity's own binding signature.
  const proof = await person.sign(new Uint8Array());
  if (proof.error) throw proof.error;
  return {
    legacy: person.did(),
    publicKey: key.publicKey.toHex(),
    mldsa65Did: key.did,
    signature: proof.ok.slice(-ED25519_SIGNATURE_LENGTH).toHex(),
  };
}

/** Writes a separate memory copy without changing any archived checkpoint. */
function fixture(
  file: string,
  populate: (put: (id: string, doc: FabricValue) => void) => void,
) {
  const db = new Database(file);
  try {
    db.exec(
      "CREATE TABLE revision(branch TEXT,id TEXT,scope_key TEXT,seq INTEGER,op_index INTEGER,op TEXT,data TEXT,commit_seq INTEGER, PRIMARY KEY(branch,id,scope_key,seq,op_index)); BEGIN",
    );
    const insert = db.prepare(
      "INSERT INTO revision VALUES ('',?,'space',?,0,'set',?,?)",
    );
    let seq = 0;
    try {
      populate((id, doc) =>
        insert.run(id, ++seq, jsonFromFabricValue(doc), seq)
      );
      db.exec("COMMIT");
    } finally {
      insert.finalize();
    }
  } finally {
    db.close();
  }
}

/** Uses fresh identities for the test ACL. No binding is asserted for a source member. */
export async function corpus(
  path: string,
  dir: string,
  legacy: string,
  catalog: Declaration[],
) {
  const spaces: Record<string, Space> = {};
  const acl: Record<string, string> = {};
  for (const role of ["OWNER", "READ"]) {
    const binding = await bind();
    acl[binding.legacy] = role;
    const file = role + ".sqlite";
    spaces[file] = {
      legacy: binding.legacy,
      home: { binding: "binding" },
      catalog: [],
    };
    fixture(join(dir, file), (put) => put("binding", { value: binding }));
  }
  const { rows, acl: original } = snapshot(path, legacy, catalog);
  const scan = {
    documents: rows.length,
    history: 0,
    topics: 0,
    comments: 0,
    inline: 0,
    missingCarryMap: 0,
    unmappedLabels: 0,
    sourceOwners:
      Object.values(original ?? {}).filter((v) => v === "OWNER").length,
  };
  const ids = new Set<string>();
  for (const row of rows) {
    scan.history += row.history;
    if (row.reason === "missing-carry-map") scan.missingCarryMap++;
    if (
      row.reason === "unmapped-label" || row.reason === "missing-root-label"
    ) scan.unmappedLabels++;
    if (row.kind === "topic-view" && row.reason === "view") ids.add(row.id);
    if (row.kind === "topics" || row.kind === "comments") {
      scan[row.kind]++;
      if (row.id === row.parent) scan.inline++;
      if (row.document) ids.add(row.id);
    }
  }
  if (!original || !scan.sourceOwners) {
    throw new Error(
      "Expected a source member list and owner for the board rehearsal",
    );
  }
  spaces["board.sqlite"] = { legacy, catalog };
  const db = immutable(path);
  try {
    const read = spaceDocumentReader(db);
    fixture(join(dir, "board.sqlite"), (put) => {
      put(aclDocId(legacy), { value: acl });
      for (const id of ids) {
        if (id === aclDocId(legacy)) throw new Error("Conflicting document");
        const doc = read(id);
        if (!doc) throw new Error("Missing current document");
        const schema = storedSchemaOf(doc, read);
        if (schema?.ref) ids.add(schema.ref.split("#")[0]);
        if (isReadableStoredCfcEnvelope(doc.cfc)) {
          for (const { label } of storedCfcEnvelopeEntries(doc.cfc)) {
            if (isCfcLabelReference(label) && read(label.$ref)) {
              ids.add(label.$ref);
            }
          }
        }
        put(id, doc);
      }
    });
  } finally {
    db.close();
  }
  return { spaces, scan };
}
