/** Synthetic signed-verb workload for spaces with no releasable Topics. */

// deno-lint-ignore no-import-prefix no-external-import -- Same SQLite pin as state-inspector.
import { Database } from "jsr:@db/sqlite@0.13.0";

import { type FabricValue, taggedHashStringOf } from "@commonfabric/data-model";
import { jsonFromFabricValue } from "@commonfabric/data-model/codecs";
import { Identity } from "@commonfabric/identity";
import { aclDocId } from "@commonfabric/memory/acl";

import type { SigningKey } from "../../row-client/src/identity/mod.ts";
import type { Declaration } from "./source.ts";
import type { TextSize, ThreadSize } from "./topic-inventory.ts";

/** Creates a verifiable binding for an ephemeral viewer of the synthetic DB. */
async function bind(key: SigningKey) {
  const person = await Identity.generate();
  const legacy = person.did();
  const statement = new TextEncoder().encode(
    "commonfabric/identity/binding\n" + legacy + "\n" + key.did,
  );
  const proof = await person.sign(statement);
  if (proof.error) throw proof.error;
  return {
    legacy,
    publicKey: key.sign(new Uint8Array()).subarray(0, 1952).toHex(),
    mldsa65Did: key.did,
    signature: proof.ok.toHex(),
  };
}

/** Keeps lengths and exercises ordinary handler trimming and rejection. */
function text(size: TextSize, index: number) {
  const fill = String.fromCharCode(97 + index % 26);
  if (size.blank) return " ".repeat(size.length);
  if (size.trimmed) return " " + fill.repeat(size.length - 1);
  return fill.repeat(size.length);
}

/** Builds an independent public fixture from counts and sizes alone. */
export async function loadProbe(
  path: string,
  threads: ThreadSize[],
  owner: SigningKey,
  member: SigningKey,
) {
  const bindings = await Promise.all([bind(owner), bind(member)]);
  const legacy = (await Identity.generate()).did();
  const db = new Database(path);
  const catalog: Declaration[] = [];
  try {
    db.exec(`CREATE TABLE revision (branch TEXT, id TEXT, scope_key TEXT,
    seq INTEGER, op_index INTEGER, op TEXT, data TEXT, commit_seq INTEGER,
    PRIMARY KEY(branch,id,scope_key,seq,op_index)); BEGIN`);
    const insert = db.prepare(
      "INSERT INTO revision VALUES ('',?,'space',?,0,'set',?,?)",
    );
    let seq = 0;
    const put = (id: string, doc: FabricValue) =>
      insert.run(id, ++seq, jsonFromFabricValue(doc), seq);
    const writer = (kind: string, properties: Record<string, FabricValue>) => {
      const schema = { type: "object", properties };
      const schemaHash = taggedHashStringOf(schema);
      const pattern = "probe-" + kind;
      catalog.push({ kind, pattern, schemaHash });
      const cfc = {
        version: 2,
        schemaHash,
        labelMap: {
          version: 1,
          entries: [{ path: [], label: { confidentiality: [] } }],
        },
      };
      return (id: string, value: FabricValue) =>
        put(id, { value, patternIdentity: { identity: pattern }, schema, cfc });
    };
    const string = { type: "string" };
    const author = { type: "object", properties: { name: string } };
    const topic = writer("topics", {
      title: string,
      body: string,
      createdBy: author,
    });
    const comment = writer("comments", { topic: string, body: string, author });
    try {
      put(aclDocId(legacy), {
        value: { [bindings[0].legacy]: "OWNER", [bindings[1].legacy]: "READ" },
      });
      for (const [i, thread] of threads.entries()) {
        const id = String(i);
        topic(id, {
          title: text(thread.title, i),
          body: text(thread.body, i),
          createdBy: { name: text(thread.author, i) },
        });
        for (const [j, c] of thread.comments.entries()) {
          comment(id + "-" + j, {
            topic: id,
            body: text(c.body, j),
            author: { name: text(c.author, j) },
          });
        }
      }
      db.exec("COMMIT");
    } finally {
      insert.finalize();
    }
  } finally {
    db.close();
  }
  return { catalog, legacy, bindings };
}
