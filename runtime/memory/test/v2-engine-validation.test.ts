/**
 * Deterministic coverage for the engine's commit/read validation paths —
 * protocol-shape rejections, branch existence/range checks, and stored-row
 * decode guards. These branches otherwise only run on malformed input or
 * corrupt rows, so exercising them here keeps the coverage of this package
 * stable instead of flapping with timing-dependent suites.
 */

import { assertEquals, assertThrows } from "@std/assert";
import { expect } from "@std/expect";
import { toFileUrl } from "@std/path";
import { storedCfcLabelHash } from "../v2/cfc-stored-envelope.ts";
import {
  applyCommit,
  close,
  type Engine,
  evictDocumentCacheEntries,
  open,
  read,
} from "../v2/engine.ts";
import {
  CODEMIRROR_CHANGESET_CODEC,
  encodeMemoryBoundary,
  ProtocolError,
} from "../v2.ts";
import {
  FabricBytes,
  FabricEpochDay,
} from "@commonfabric/data-model/fabric-primitives";
import { taggedHashStringOf } from "@commonfabric/data-model";
import { linkRefFrom } from "@commonfabric/data-model/cell-rep";
import { internSchemaAsTaggedHashString } from "@commonfabric/data-model-schema";
import { test } from "@commonfabric/test-support/test";

const withEngine = async (
  fn: (engine: Engine) => void | Promise<void>,
): Promise<void> => {
  const path = await Deno.makeTempFile({ suffix: ".sqlite" });
  const engine = await open({ url: toFileUrl(path) });
  try {
    await fn(engine);
  } finally {
    close(engine);
    await Deno.remove(path);
  }
};

const setOp = (id: string, value: unknown) =>
  ({ op: "set", id, value: { value } }) as never;

/**
 * The name a version-3 label tree holds `label` under where no other label of
 * the tree shares it: the first 8 characters of its content hash.
 */
const treeNameOf = (label: unknown): string => {
  const hash = storedCfcLabelHash(label as never);
  if (hash === undefined) throw new Error("the label names no hash");
  return hash.slice(0, 8);
};

const commit = (localSeq: number, extra: Record<string, unknown>) =>
  ({
    localSeq,
    reads: { confirmed: [], pending: [] },
    operations: [],
    ...extra,
  }) as never;

test("rejects a commit with no operations, reads, or preconditions", async () => {
  await withEngine((engine) => {
    assertThrows(
      () => applyCommit(engine, { sessionId: "s:a", commit: commit(1, {}) }),
      Error,
      "requires operations, reads, or preconditions",
    );
  });
});

test("rejects commits and reads against an unknown branch", async () => {
  await withEngine((engine) => {
    assertThrows(
      () =>
        applyCommit(engine, {
          sessionId: "s:a",
          commit: commit(1, {
            branch: "nope",
            operations: [setOp("of:fid1:a", 1)],
          }),
        }),
      Error,
      "unknown branch: nope",
    );
    assertThrows(
      () => read(engine, { id: "of:fid1:a", branch: "nope" } as never),
      Error,
      "unknown branch: nope",
    );
  });
});

test("rejects reads at a seq beyond the branch head", async () => {
  await withEngine((engine) => {
    assertThrows(
      () => read(engine, { id: "of:fid1:a", seq: 999 } as never),
      Error,
      "out of range",
    );
  });
});

test("rejects stored revision rows that decode to non-documents", async () => {
  await withEngine((engine) => {
    applyCommit(engine, {
      sessionId: "s:a",
      commit: commit(1, { operations: [setOp("of:fid1:bad", 1)] }),
    });
    // Corrupt the stored row in place: a VALID boundary encoding whose root
    // is an array, not the plain-object root every stored document must be.
    engine.database.prepare(
      `UPDATE revision SET data = :data WHERE id = 'of:fid1:bad'`,
    ).run({ data: encodeMemoryBoundary([1]) });
    assertThrows(
      () => read(engine, { id: "of:fid1:bad" } as never),
      Error,
      "stored documents must be plain object roots",
    );
  });
});

test("rejects stored revision rows with an unexpected op", async () => {
  await withEngine((engine) => {
    applyCommit(engine, {
      sessionId: "s:a",
      commit: commit(1, { operations: [setOp("of:fid1:odd", 1)] }),
    });
    engine.database.prepare(
      `UPDATE revision SET op = 'bogus' WHERE id = 'of:fid1:odd'`,
    ).run({});
    assertThrows(
      () => read(engine, { id: "of:fid1:odd" } as never),
      Error,
      "unexpected stored revision op",
    );
  });
});

test("a valid set still reads back after the validation batteries", async () => {
  await withEngine((engine) => {
    applyCommit(engine, {
      sessionId: "s:a",
      commit: commit(1, { operations: [setOp("of:fid1:ok", 7)] }),
    });
    assertEquals(read(engine, { id: "of:fid1:ok" } as never), { value: 7 });
  });
});

test("admits no operation but `set` against a content-addressed document", async () => {
  await withEngine((engine) => {
    const schema = { type: "string", title: "immutable" } as const;
    const id = `cid:${internSchemaAsTaggedHashString(schema)}`;
    applyCommit(engine, {
      sessionId: "s:a",
      commit: commit(1, { operations: [setOp(id, schema)] }),
    });
    // Every operation the protocol carries beside `set`, so that an
    // operation added to the union is refused here by default rather
    // than admitted by an enumeration that forgot it. `sqlite` writes no
    // entity and so names no id.
    const refused = [
      { op: "delete", id },
      { op: "patch", id, patches: [] },
      {
        op: "apply-op",
        id,
        path: ["text"],
        codec: CODEMIRROR_CHANGESET_CODEC,
        submissionId: "sub-1",
        base: null,
        payload: [],
      },
      {
        op: "release-op-field",
        id,
        path: ["text"],
        codec: CODEMIRROR_CHANGESET_CODEC,
        cursor: { epoch: 1, version: 1 },
      },
    ];
    for (const [index, operation] of refused.entries()) {
      assertThrows(
        () =>
          applyCommit(engine, {
            sessionId: "s:a",
            commit: commit(2 + index, { operations: [operation] as never }),
          }),
        ProtocolError,
        `cannot ${operation.op} content-addressed document`,
      );
    }
    // An idempotent re-set stays legal: it is how writers install closures.
    applyCommit(engine, {
      sessionId: "s:a",
      commit: commit(2 + refused.length, {
        operations: [setOp(id, schema)],
      }),
    });
  });
});

test("compares content-addressed sets by content inside special objects", async () => {
  await withEngine((engine) => {
    // A special object keeps its state in private fields, which a naive
    // structural walk conflates across distinct instances (CT-1770); the
    // guard compares canonical content, so a difference inside one is a
    // difference.
    const bytesDoc = (byte: number) => ({
      payload: new FabricBytes(new Uint8Array([byte])),
    });
    const id = `cid:${taggedHashStringOf(bytesDoc(1))}`;
    assertThrows(
      () =>
        applyCommit(engine, {
          sessionId: "s:a",
          commit: commit(1, {
            operations: [setOp(id, bytesDoc(1)), setOp(id, bytesDoc(2))],
          }),
        }),
      ProtocolError,
      "conflicting sets of content-addressed document",
    );
    applyCommit(engine, {
      sessionId: "s:a",
      commit: commit(2, { operations: [setOp(id, bytesDoc(1))] }),
    });
    assertThrows(
      () =>
        applyCommit(engine, {
          sessionId: "s:a",
          commit: commit(3, { operations: [setOp(id, bytesDoc(2))] }),
        }),
      ProtocolError,
      "cannot change content-addressed document",
    );
  });
});

test("accepts a content-addressed document whose content hashes to its id", async () => {
  await withEngine((engine) => {
    // A string, through the general content hash...
    const code = "export const answer = 42;";
    const codeId = `cid:${taggedHashStringOf(code)}`;
    // ...an object that is not a schema, through the same hash...
    const blob = { kind: "blob", bytes: [1, 2, 3] };
    const blobId = `cid:${taggedHashStringOf(blob)}`;
    // ...and a schema, through the schema hash.
    const schema = { type: "string", title: "accepted" } as const;
    const schemaId = `cid:${internSchemaAsTaggedHashString(schema)}`;
    applyCommit(engine, {
      sessionId: "s:a",
      commit: commit(1, {
        operations: [
          setOp(codeId, code),
          setOp(blobId, blob),
          setOp(schemaId, schema),
        ],
      }),
    });
    assertEquals(read(engine, { id: codeId, branch: "" }), { value: code });
    assertEquals(read(engine, { id: blobId, branch: "" }), { value: blob });
    assertEquals(read(engine, { id: schemaId, branch: "" }), {
      value: schema,
    });
  });
});

test("rejects a content-addressed document whose content hashes to neither its id nor its schema id", async () => {
  await withEngine((engine) => {
    const codeId = `cid:${taggedHashStringOf("export const answer = 42;")}`;
    assertThrows(
      () =>
        applyCommit(engine, {
          sessionId: "s:a",
          commit: commit(1, {
            operations: [setOp(codeId, "export const answer = 43;")],
          }),
        }),
      ProtocolError,
      "whose content does not hash to its id",
    );
    // A schema under an id that is neither of its hashes is refused too.
    assertThrows(
      () =>
        applyCommit(engine, {
          sessionId: "s:a",
          commit: commit(2, {
            operations: [setOp("cid:fid1:placeholder", { type: "string" })],
          }),
        }),
      ProtocolError,
      "whose content does not hash to its id",
    );
  });
});

test("rejects a content-addressed set whose value is not a document", async () => {
  await withEngine((engine) => {
    // A `FabricEpochDay` where the document belongs. Its `value` member is
    // the `bigint` it holds, and the id is that `bigint`'s hash, so under this
    // id the content check alone would pass it.
    const day = new FabricEpochDay(20_000n);
    const id = `cid:${taggedHashStringOf(day.value)}`;
    assertThrows(
      () =>
        applyCommit(engine, {
          sessionId: "s:a",
          commit: commit(1, {
            operations: [{ op: "set", id, value: day }],
          }),
        }),
      ProtocolError,
      "to something other than a document",
    );
  });
});

test("rejects a set that changes a content-addressed document", async () => {
  await withEngine((engine) => {
    const settled = { type: "string", title: "settled" } as const;
    const settledId = `cid:${internSchemaAsTaggedHashString(settled)}`;
    applyCommit(engine, {
      sessionId: "s:a",
      commit: commit(1, { operations: [setOp(settledId, settled)] }),
    });
    assertThrows(
      () =>
        applyCommit(engine, {
          sessionId: "s:a",
          commit: commit(2, {
            operations: [setOp(settledId, { type: "number" })],
          }),
        }),
      ProtocolError,
      "cannot change content-addressed document",
    );
    const conflicted = { type: "string", title: "conflicted" } as const;
    const conflictedId = `cid:${internSchemaAsTaggedHashString(conflicted)}`;
    assertThrows(
      () =>
        applyCommit(engine, {
          sessionId: "s:a",
          commit: commit(3, {
            operations: [
              setOp(conflictedId, conflicted),
              setOp(conflictedId, { type: "number" }),
            ],
          }),
        }),
      ProtocolError,
      "conflicting sets of content-addressed document",
    );
    // Identical duplicate sets within one commit are the idempotent case.
    const duplicated = { type: "boolean", title: "duplicated" } as const;
    const duplicatedId = `cid:${internSchemaAsTaggedHashString(duplicated)}`;
    applyCommit(engine, {
      sessionId: "s:a",
      commit: commit(4, {
        operations: [
          setOp(duplicatedId, duplicated),
          setOp(duplicatedId, duplicated),
        ],
      }),
    });
  });
});

test("rejects a content-addressed document written at a non-space scope", async () => {
  await withEngine((engine) => {
    // A scoped partition could hold a divergent copy under one cid: id —
    // the immutability check reads at the operation's scope, and readers
    // resolve cid: documents at space scope only.
    assertThrows(
      () =>
        applyCommit(engine, {
          sessionId: "s:a",
          principal: "did:key:alice",
          commit: commit(1, {
            operations: [{
              op: "set",
              id: "cid:fid1:scoped",
              scope: "user",
              value: { value: { type: "string" } },
            } as never],
          }),
        }),
      ProtocolError,
      "cannot write content-addressed document cid:fid1:scoped at user scope",
    );
  });
});

test("validates the schema closure a commit's content references", async () => {
  await withEngine((engine) => {
    const leafSchema = { type: "string", title: "closure-leaf" } as const;
    const leafHash = internSchemaAsTaggedHashString(leafSchema);
    const rootSchema = {
      type: "object",
      properties: { x: { $ref: `cid:${leafHash}` } },
    } as const;
    const rootHash = internSchemaAsTaggedHashString(rootSchema);
    const carrier = (target: string) => ({
      linked: {
        "/": {
          "link@1": {
            id: target,
            path: [],
            schema: { $ref: `cid:${rootHash}` },
          },
        },
      },
    });

    // A reference nothing backs is rejected outright.
    assertThrows(
      () =>
        applyCommit(engine, {
          sessionId: "s:a",
          commit: commit(1, {
            operations: [setOp("of:closure-carrier", carrier("of:t1"))],
          }),
        }),
      ProtocolError,
      "neither included in the commit nor stored in the space",
    );

    // The whole closure included in the SAME commit is accepted...
    applyCommit(engine, {
      sessionId: "s:a",
      commit: commit(2, {
        operations: [
          setOp("of:closure-carrier", carrier("of:t1")),
          setOp(`cid:${rootHash}`, rootSchema),
          setOp(`cid:${leafHash}`, leafSchema),
        ],
      }),
    });

    // ...and once stored, it satisfies later commits by itself.
    applyCommit(engine, {
      sessionId: "s:a",
      commit: commit(3, {
        operations: [setOp("of:closure-carrier-2", carrier("of:t2"))],
      }),
    });
  });
});

test("rejects incomplete or forged closures included in a commit", async () => {
  await withEngine((engine) => {
    const leafSchema = { type: "number", title: "partial-leaf" } as const;
    const leafHash = internSchemaAsTaggedHashString(leafSchema);
    const rootSchema = {
      type: "object",
      properties: { y: { $ref: `cid:${leafHash}` } },
    } as const;
    const rootHash = internSchemaAsTaggedHashString(rootSchema);

    // Installing the root without its dependency is an incomplete closure:
    // the walk is transitive.
    assertThrows(
      () =>
        applyCommit(engine, {
          sessionId: "s:a",
          commit: commit(1, {
            operations: [setOp(`cid:${rootHash}`, rootSchema)],
          }),
        }),
      ProtocolError,
      "neither included in the commit nor stored in the space",
    );

    // Forged content under a referenced id is rejected by the identity
    // check on its own install, so a forged first-install cannot back a
    // reference.
    assertThrows(
      () =>
        applyCommit(engine, {
          sessionId: "s:a",
          commit: commit(2, {
            operations: [
              setOp(`cid:${rootHash}`, rootSchema),
              setOp(`cid:${leafHash}`, { type: "boolean", title: "forged" }),
            ],
          }),
        }),
      ProtocolError,
      "whose content does not hash to its id",
    );

    // Content that verifies against its id but is not a schema cannot back
    // a schema reference either: a code document's string is content the
    // namespace holds, and no schema.
    const code = "export const notASchema = true;";
    const codeId = `cid:${taggedHashStringOf(code)}`;
    assertThrows(
      () =>
        applyCommit(engine, {
          sessionId: "s:a",
          commit: commit(2, {
            operations: [
              setOp(codeId, code),
              setOp("of:code-as-schema-carrier", {
                linked: {
                  "/": {
                    "link@1": {
                      id: "of:code-as-schema-target",
                      path: [],
                      schema: { $ref: codeId },
                    },
                  },
                },
              }),
            ],
          }),
        }),
      ProtocolError,
      "whose included content does not verify",
    );

    // A patch's own values introduce requirements too.
    applyCommit(engine, {
      sessionId: "s:a",
      commit: commit(3, {
        operations: [setOp("of:patched-carrier", { plain: true })],
      }),
    });
    assertThrows(
      () =>
        applyCommit(engine, {
          sessionId: "s:a",
          commit: commit(4, {
            operations: [{
              op: "patch",
              id: "of:patched-carrier",
              patches: [{
                op: "add",
                path: "/value/linked",
                value: {
                  "/": {
                    "link@1": {
                      id: "of:patched-target",
                      path: [],
                      schema: { $ref: `cid:${rootHash}` },
                    },
                  },
                },
              }],
            } as never],
          }),
        }),
      ProtocolError,
      "neither included in the commit nor stored in the space",
    );
  });
});

test("serves a repeat schema reference from the per-engine verification cache", async () => {
  await withEngine((engine) => {
    const leaf = { type: "string", title: "cache-hit-leaf" } as const;
    const leafHash = internSchemaAsTaggedHashString(leaf);
    const schema = {
      type: "object",
      properties: { x: { $ref: `cid:${leafHash}` } },
    } as const;
    const hash = internSchemaAsTaggedHashString(schema);
    const carrier = (target: string) => ({
      linked: {
        "/": {
          "link@1": {
            id: target,
            path: [],
            schema: { $ref: `cid:${hash}` },
          },
        },
      },
    });
    applyCommit(engine, {
      sessionId: "s:a",
      commit: commit(1, {
        operations: [
          setOp(`cid:${hash}`, schema),
          setOp(`cid:${leafHash}`, leaf),
        ],
      }),
    });
    // The first stored-backed reference verifies by re-hashing the stored
    // content and caches the verdict...
    applyCommit(engine, {
      sessionId: "s:a",
      commit: commit(2, {
        operations: [setOp("of:cache-carrier-1", carrier("of:t1"))],
      }),
    });
    // ...and a repeat reference is served from that cache: the document is
    // immutable, so its unchanged seq revalidates it without re-hashing,
    // and the cached entry re-enqueues its own dependencies.
    applyCommit(engine, {
      sessionId: "s:a",
      commit: commit(3, {
        operations: [setOp("of:cache-carrier-2", carrier("of:t2"))],
      }),
    });
    assertEquals(read(engine, { id: "of:cache-carrier-2" } as never), {
      value: carrier("of:t2"),
    });
  });
});

test("rejects a reference backed by a stored cid: document holding other content", async () => {
  await withEngine((engine) => {
    const claimed = { type: "string", title: "impostor-claim" } as const;
    const claimedHash = internSchemaAsTaggedHashString(claimed);
    applyCommit(engine, {
      sessionId: "s:a",
      commit: commit(1, {
        operations: [setOp(`cid:${claimedHash}`, claimed)],
      }),
    });
    // The commit API admits nothing under an id its content does not hash
    // to, so an impostor reaches storage only out of band — modeled here by
    // direct database manipulation, as genuine corruption would.
    const forged = encodeMemoryBoundary({
      value: { type: "boolean", title: "impostor" },
    });
    engine.database.prepare(
      `UPDATE revision SET data = :data, seq = seq + 1 WHERE id = :id`,
    ).run({ data: forged, id: `cid:${claimedHash}` });
    engine.database.prepare(
      `UPDATE head SET seq = seq + 1 WHERE id = :id`,
    ).run({ id: `cid:${claimedHash}` });
    // It cannot back a schema reference: satisfaction re-hashes the stored
    // content against the id the reference claims.
    assertThrows(
      () =>
        applyCommit(engine, {
          sessionId: "s:a",
          commit: commit(2, {
            operations: [
              setOp("of:impostor-carrier", {
                linked: {
                  "/": {
                    "link@1": {
                      id: "of:impostor-target",
                      path: [],
                      schema: { $ref: `cid:${claimedHash}` },
                    },
                  },
                },
              }),
            ],
          }),
        }),
      ProtocolError,
      "whose stored content does not verify",
    );
  });
});

test("treats an $alias-shaped record as plain data at the commit boundary", async () => {
  await withEngine((engine) => {
    // An alias is a binding only by context. To the commit boundary this
    // record is plain data, so the `cid:` ref inside its `schema` member
    // creates no closure obligation — a document that merely looks like a
    // binding must never have its commit rejected over one.
    const hash = internSchemaAsTaggedHashString({
      type: "string",
      title: "alias-data-leaf",
    });
    applyCommit(engine, {
      sessionId: "s:a",
      commit: commit(1, {
        operations: [
          setOp("of:alias-data-carrier", {
            bound: {
              $alias: {
                cell: "argument",
                path: ["field"],
                schema: { $ref: `cid:${hash}` },
              },
            },
          }),
        ],
      }),
    });
    assertEquals(
      read(engine, { id: "of:alias-data-carrier" } as never) !== null,
      true,
    );
  });
});
test("applies an identical content-addressed re-set as a no-op", async () => {
  await withEngine((engine) => {
    const schema = { type: "string", title: "elided-re-set" } as const;
    const id = `cid:${internSchemaAsTaggedHashString(schema)}`;
    const install = applyCommit(engine, {
      sessionId: "s:a",
      commit: commit(1, { operations: [setOp(id, schema)] }),
    });
    assertEquals(install.revisions.length, 1);
    assertEquals(install.elidedOpIndexes, undefined);
    const headSeq = engine.database.prepare(
      `SELECT seq FROM head WHERE id = :id`,
    ).get<{ seq: number }>({ id })!.seq;

    // The identical re-set is proven unchanged by the immutability
    // comparison, so it applies as a no-op: no revision, no head advance —
    // and therefore nothing for fan-out to deliver — while the commit
    // itself still records and advances the space log.
    const reSet = applyCommit(engine, {
      sessionId: "s:a",
      commit: commit(2, {
        operations: [
          setOp(id, schema),
          setOp(id, schema),
          setOp("of:elide-bystander", { n: 1 }),
        ],
      }),
    });
    assertEquals(reSet.seq > install.seq, true);
    assertEquals(reSet.elidedOpIndexes, [0, 1]);
    assertEquals(reSet.revisions.map((revision) => revision.id), [
      "of:elide-bystander",
    ]);
    const after = engine.database.prepare(
      `SELECT seq FROM head WHERE id = :id`,
    ).get<{ seq: number }>({ id })!.seq;
    assertEquals(after, headSeq);

    // A differing re-set still cannot slip through as an elision.
    assertThrows(
      () =>
        applyCommit(engine, {
          sessionId: "s:a",
          commit: commit(3, {
            operations: [setOp(id, { type: "number", title: "changed" })],
          }),
        }),
      ProtocolError,
      "cannot change content-addressed document",
    );
  });
});

test("a replayed eliding commit reports its elision again", async () => {
  await withEngine((engine) => {
    const schema = { type: "string", title: "replayed-elision" } as const;
    const id = `cid:${internSchemaAsTaggedHashString(schema)}`;
    applyCommit(engine, {
      sessionId: "s:a",
      commit: commit(1, { operations: [setOp(id, schema)] }),
    });
    const elidingCommit = commit(2, { operations: [setOp(id, schema)] });
    const first = applyCommit(engine, {
      sessionId: "s:a",
      commit: elidingCommit,
    });
    assertEquals(first.elidedOpIndexes, [0]);
    // The replay returns the stored result — including the elision report,
    // which persisted no revision and must be re-derived, or the accept
    // path would classify the unchanged document as dirty.
    const replayed = applyCommit(engine, {
      sessionId: "s:a",
      commit: elidingCommit,
    });
    assertEquals(replayed.seq, first.seq);
    assertEquals(replayed.elidedOpIndexes, [0]);
    assertEquals(replayed.revisions, []);
  });
});

test("validates the schema document a result's `schema` metadata references", async () => {
  await withEngine((engine) => {
    const resultSchema = {
      type: "object",
      properties: { title: { type: "string" } },
      required: ["title"],
    } as const;
    const resultHash = internSchemaAsTaggedHashString(resultSchema);
    const docWithSchemaMeta = (id: string, hash: string) =>
      ({
        op: "set",
        id,
        value: { value: { title: "v" }, schema: { $ref: `cid:${hash}` } },
      }) as never;

    // The reserved root `schema` member is a schema position in the link
    // spelling: a reference nothing backs is the same broken closure a
    // dangling link `$ref` would create.
    assertThrows(
      () =>
        applyCommit(engine, {
          sessionId: "s:a",
          commit: commit(1, {
            operations: [docWithSchemaMeta("of:result-carrier", resultHash)],
          }),
        }),
      ProtocolError,
      "neither included in the commit nor stored in the space",
    );

    // The document included in the SAME commit is accepted...
    applyCommit(engine, {
      sessionId: "s:a",
      commit: commit(2, {
        operations: [
          docWithSchemaMeta("of:result-carrier", resultHash),
          setOp(`cid:${resultHash}`, resultSchema),
        ],
      }),
    });

    // ...and once stored, it satisfies later metadata by itself.
    applyCommit(engine, {
      sessionId: "s:a",
      commit: commit(3, {
        operations: [docWithSchemaMeta("of:result-carrier-2", resultHash)],
      }),
    });

    // A patch landing a reference AT the member is validated through the
    // post-patch document, like a patch landing a CFC envelope.
    const missingSchema = {
      type: "object",
      properties: { later: { type: "number" } },
    } as const;
    const missingHash = internSchemaAsTaggedHashString(missingSchema);
    assertThrows(
      () =>
        applyCommit(engine, {
          sessionId: "s:a",
          commit: commit(4, {
            operations: [
              {
                op: "patch",
                id: "of:result-carrier",
                patches: [{
                  op: "replace",
                  path: "/schema",
                  value: { $ref: `cid:${missingHash}` },
                }],
              } as never,
            ],
          }),
        }),
      ProtocolError,
      "neither included in the commit nor stored in the space",
    );

    // Moving document content into the member is the same landing.
    applyCommit(engine, {
      sessionId: "s:a",
      commit: commit(5, {
        operations: [{
          op: "set",
          id: "of:move-result-carrier",
          value: { value: { hoard: { $ref: `cid:${missingHash}` } } },
        } as never],
      }),
    });
    assertThrows(
      () =>
        applyCommit(engine, {
          sessionId: "s:a",
          commit: commit(6, {
            operations: [
              {
                op: "patch",
                id: "of:move-result-carrier",
                patches: [{
                  op: "move",
                  from: "/value/hoard",
                  path: "/schema",
                }],
              } as never,
            ],
          }),
        }),
      ProtocolError,
      "neither included in the commit nor stored in the space",
    );

    // The same move with the document backing it lands.
    applyCommit(engine, {
      sessionId: "s:a",
      commit: commit(7, {
        operations: [
          setOp(`cid:${missingHash}`, missingSchema),
          {
            op: "patch",
            id: "of:move-result-carrier",
            patches: [{ op: "move", from: "/value/hoard", path: "/schema" }],
          } as never,
        ],
      }),
    });
    assertEquals(
      (read(engine, { id: "of:move-result-carrier" } as never) as {
        schema?: unknown;
      })?.schema,
      { $ref: `cid:${missingHash}` },
    );

    // The member's grammar has two forms. A `cid:` reference in any other
    // position — nested inside an inline schema, or a root reference with
    // sibling keywords — is refused outright, as is a non-schema value,
    // whether a set or a patch lands it, before any backing is consulted.
    const hybridNested = {
      type: "object",
      properties: { nested: { $ref: `cid:${resultHash}` } },
    };
    const hybridSiblings = { $ref: `cid:${resultHash}`, title: "sibling" };
    for (const malformed of [null, hybridNested, hybridSiblings]) {
      assertThrows(
        () =>
          applyCommit(engine, {
            sessionId: "s:a",
            commit: commit(8, {
              operations: [{
                op: "set",
                id: "of:hybrid-carrier",
                value: { value: { title: "v" }, schema: malformed },
              } as never],
            }),
          }),
        ProtocolError,
        "malformed schema metadata",
      );
      assertThrows(
        () =>
          applyCommit(engine, {
            sessionId: "s:a",
            commit: commit(8, {
              operations: [{
                op: "patch",
                id: "of:result-carrier",
                patches: [{ op: "replace", path: "/schema", value: malformed }],
              } as never],
            }),
          }),
        ProtocolError,
        "malformed schema metadata",
      );
    }

    // Every `cid:` document carries the member the same way: content
    // addressing hashes `.value` alone, so a schema document and a blob
    // whose value happens to be schema-shaped are indistinguishable, and
    // the member is validated like an ordinary document's on both. Backed
    // lands; unbacked is refused. A forged backing cannot exist: the install
    // that would supply it is itself refused by the content identity check,
    // which is what the commit below trips.
    const blob = { bytes: "not a schema" };
    const blobId = `cid:${taggedHashStringOf(blob)}`;
    assertThrows(
      () =>
        applyCommit(engine, {
          sessionId: "s:a",
          commit: commit(9, {
            operations: [{
              op: "set",
              id: blobId,
              value: { value: blob, schema: { $ref: "cid:fid1:unbacked" } },
            } as never],
          }),
        }),
      ProtocolError,
      "neither included in the commit nor stored in the space",
    );
    const forgedSchema = { type: "object", title: "forged" } as const;
    const forgedHash = internSchemaAsTaggedHashString(forgedSchema);
    assertThrows(
      () =>
        applyCommit(engine, {
          sessionId: "s:a",
          commit: commit(9, {
            operations: [
              {
                op: "set",
                id: blobId,
                value: { value: blob, schema: { $ref: `cid:${forgedHash}` } },
              } as never,
              setOp(`cid:${forgedHash}`, { ...forgedSchema, title: "other" }),
            ],
          }),
        }),
      ProtocolError,
      "whose content does not hash to its id",
    );
    const blobWithMeta = {
      op: "set",
      id: blobId,
      value: { value: blob, schema: { $ref: `cid:${resultHash}` } },
    } as never;
    applyCommit(engine, {
      sessionId: "s:a",
      commit: commit(9, { operations: [blobWithMeta] }),
    });
    const schemaShaped = { type: "boolean", title: "schema-shaped" } as const;
    const schemaShapedId = `cid:${
      internSchemaAsTaggedHashString(schemaShaped)
    }`;
    assertThrows(
      () =>
        applyCommit(engine, {
          sessionId: "s:a",
          commit: commit(10, {
            operations: [{
              op: "set",
              id: schemaShapedId,
              value: {
                value: schemaShaped,
                schema: { $ref: "cid:fid1:unbacked" },
              },
            } as never],
          }),
        }),
      ProtocolError,
      "neither included in the commit nor stored in the space",
    );
    applyCommit(engine, {
      sessionId: "s:a",
      commit: commit(10, {
        operations: [{
          op: "set",
          id: schemaShapedId,
          value: { value: schemaShaped, schema: { $ref: `cid:${resultHash}` } },
        } as never],
      }),
    });

    // The member rides the `cid:` immutability rule with the rest of the
    // envelope: an identical re-set is the idempotent install, a re-set
    // that changes the member is a change to a content-addressed document.
    applyCommit(engine, {
      sessionId: "s:a",
      commit: commit(11, { operations: [blobWithMeta] }),
    });
    assertThrows(
      () =>
        applyCommit(engine, {
          sessionId: "s:a",
          commit: commit(12, {
            operations: [{
              op: "set",
              id: blobId,
              value: { value: blob, schema: { $ref: `cid:${missingHash}` } },
            } as never],
          }),
        }),
      ProtocolError,
      "cannot change content-addressed document",
    );
  });
});

test("validates the schema document a CFC envelope's schemaHash references", async () => {
  await withEngine((engine) => {
    const envelopeSchema = {
      type: "object",
      properties: { field: { type: "string" } },
      ifc: { confidentiality: ["secret"] },
    } as const;
    const envelopeHash = internSchemaAsTaggedHashString(envelopeSchema);
    const docWithMetadata = (schemaHash: string) =>
      ({
        op: "set",
        id: "of:envelope-carrier",
        value: {
          value: { field: "v" },
          cfc: {
            version: 1,
            schemaHash,
            labelMap: { version: 1, entries: [] },
          },
        },
      }) as never;

    // Metadata naming a document nothing backs is rejected — the same
    // broken closure a dangling link `$ref` would create, spelled as a
    // bare hash at the reserved `cfc` position.
    assertThrows(
      () =>
        applyCommit(engine, {
          sessionId: "s:a",
          commit: commit(1, {
            operations: [docWithMetadata(envelopeHash)],
          }),
        }),
      ProtocolError,
      "neither included in the commit nor stored in the space",
    );

    // The document included in the SAME commit is accepted...
    applyCommit(engine, {
      sessionId: "s:a",
      commit: commit(2, {
        operations: [
          docWithMetadata(envelopeHash),
          setOp(`cid:${envelopeHash}`, envelopeSchema),
        ],
      }),
    });

    // ...and once stored, it satisfies later metadata by itself.
    applyCommit(engine, {
      sessionId: "s:a",
      commit: commit(3, {
        operations: [docWithMetadata(envelopeHash)],
      }),
    });

    // The boundary polices backing, not spelling: a `schemaHash` in any
    // format is the reference, and one no content can verify against is
    // permanently unbackable — refused here rather than reading as
    // unreadable later.
    assertThrows(
      () =>
        applyCommit(engine, {
          sessionId: "s:a",
          commit: commit(4, {
            operations: [
              {
                op: "set",
                id: "of:junk-envelope-carrier",
                value: {
                  value: { field: "v" },
                  cfc: {
                    version: 1,
                    schemaHash: "seed-schema",
                    labelMap: { version: 1, entries: [] },
                  },
                },
              } as never,
            ],
          }),
        }),
      ProtocolError,
      "neither included in the commit nor stored in the space",
    );

    // The patch spelling of the same landing is validated too.
    const missingSchema = {
      type: "object",
      properties: { other: { type: "number" } },
    } as const;
    const missingHash = internSchemaAsTaggedHashString(missingSchema);
    assertThrows(
      () =>
        applyCommit(engine, {
          sessionId: "s:a",
          commit: commit(5, {
            operations: [
              {
                op: "patch",
                id: "of:envelope-carrier",
                patches: [{
                  op: "replace",
                  path: "/cfc",
                  value: {
                    version: 1,
                    schemaHash: missingHash,
                    labelMap: { version: 1, entries: [] },
                  },
                }],
              } as never,
            ],
          }),
        }),
      ProtocolError,
      "neither included in the commit nor stored in the space",
    );

    // A ROOT-level replace smuggles the same landing inside a whole
    // document value.
    assertThrows(
      () =>
        applyCommit(engine, {
          sessionId: "s:a",
          commit: commit(6, {
            operations: [
              {
                op: "patch",
                id: "of:envelope-carrier",
                patches: [{
                  op: "replace",
                  path: "",
                  value: {
                    value: { field: "v" },
                    cfc: {
                      version: 1,
                      schemaHash: missingHash,
                      labelMap: { version: 1, entries: [] },
                    },
                  },
                }],
              } as never,
            ],
          }),
        }),
      ProtocolError,
      "neither included in the commit nor stored in the space",
    );

    // A MOVE converts plain document data into a metadata reference: the
    // installed value exists only post-patch, so only the post-patch scan
    // sees it.
    applyCommit(engine, {
      sessionId: "s:a",
      commit: commit(7, {
        operations: [{
          op: "set",
          id: "of:move-carrier",
          value: { value: { hoard: missingHash } },
        } as never],
      }),
    });
    assertThrows(
      () =>
        applyCommit(engine, {
          sessionId: "s:a",
          commit: commit(8, {
            operations: [
              {
                op: "patch",
                id: "of:move-carrier",
                patches: [{
                  op: "add",
                  path: "/cfc",
                  value: { version: 1, labelMap: { version: 1, entries: [] } },
                }, {
                  op: "move",
                  from: "/value/hoard",
                  path: "/cfc/schemaHash",
                }],
              } as never,
            ],
          }),
        }),
      ProtocolError,
      "neither included in the commit nor stored in the space",
    );

    // The same move with the document backing it lands.
    applyCommit(engine, {
      sessionId: "s:a",
      commit: commit(9, {
        operations: [
          setOp(`cid:${missingHash}`, missingSchema),
          {
            op: "patch",
            id: "of:move-carrier",
            patches: [{
              op: "add",
              path: "/cfc",
              value: { version: 1, labelMap: { version: 1, entries: [] } },
            }, {
              op: "move",
              from: "/value/hoard",
              path: "/cfc/schemaHash",
            }],
          } as never,
        ],
      }),
    });

    // A cfc-touching sequence that cannot APPLY is not the validator's to
    // judge: the closure scan skips it, and the commit's own application
    // refuses it on its own terms.
    assertThrows(
      () =>
        applyCommit(engine, {
          sessionId: "s:a",
          commit: commit(10, {
            operations: [
              {
                op: "patch",
                id: "of:move-carrier",
                patches: [{ op: "replace", path: "", value: 42 }],
              } as never,
            ],
          }),
        }),
      Error,
      "entity document",
    );

    // A SCOPED patch replays over the document at its OWN scope — the
    // space-scoped instance (absent here) is not the document a
    // user-scoped patch lands on, and validating against it would let a
    // scoped envelope be re-pointed at an unbacked hash.
    applyCommit(engine, {
      sessionId: "s:a",
      principal: "did:key:scoped-author",
      commit: commit(11, {
        operations: [{
          op: "set",
          id: "of:scoped-envelope-carrier",
          scope: "user",
          value: {
            value: { field: "v" },
            cfc: {
              version: 1,
              schemaHash: envelopeHash,
              labelMap: { version: 1, entries: [] },
            },
          },
        } as never],
      }),
    });
    assertThrows(
      () =>
        applyCommit(engine, {
          sessionId: "s:a",
          principal: "did:key:scoped-author",
          commit: commit(12, {
            operations: [{
              op: "patch",
              id: "of:scoped-envelope-carrier",
              scope: "user",
              patches: [{
                op: "replace",
                path: "/cfc/schemaHash",
                value: "fid1:scoped-unbacked-hash",
              }],
            } as never],
          }),
        }),
      ProtocolError,
      "neither included in the commit nor stored in the space",
    );

    // A delete between them clears the staged base: the patch that
    // follows replays over an absent document, and the envelope it adds
    // there is validated like any other landing.
    assertThrows(
      () =>
        applyCommit(engine, {
          sessionId: "s:a",
          commit: commit(14, {
            operations: [{
              op: "set",
              id: "of:delete-then-patch-carrier",
              value: { value: { field: "v" } },
            } as never, {
              op: "delete",
              id: "of:delete-then-patch-carrier",
            } as never, {
              op: "patch",
              id: "of:delete-then-patch-carrier",
              patches: [{
                op: "add",
                path: "/cfc",
                value: {
                  version: 1,
                  schemaHash: "fid1:post-delete-unbacked",
                  labelMap: { version: 1, entries: [] },
                },
              }],
            } as never],
          }),
        }),
      ProtocolError,
      "neither included in the commit nor stored in the space",
    );

    // Operations in ONE commit compose: a set stages the base a later
    // patch rewrites, so the patch validates against what THIS commit
    // leaves, never against durable pre-commit state alone.
    assertThrows(
      () =>
        applyCommit(engine, {
          sessionId: "s:a",
          commit: commit(13, {
            operations: [{
              op: "set",
              id: "of:intra-commit-carrier",
              value: {
                value: { field: "v" },
                cfc: {
                  version: 1,
                  schemaHash: "",
                  labelMap: { version: 1, entries: [] },
                },
              },
            } as never, {
              op: "patch",
              id: "of:intra-commit-carrier",
              patches: [{
                op: "replace",
                path: "/cfc/schemaHash",
                value: "fid1:intra-commit-unbacked",
              }],
            } as never],
          }),
        }),
      ProtocolError,
      "neither included in the commit nor stored in the space",
    );
  });
});

test("validates the label documents a version-2 CFC envelope references", async () => {
  await withEngine((engine) => {
    const envelopeSchema = {
      type: "object",
      properties: { field: { type: "string" } },
    } as const;
    const envelopeHash = internSchemaAsTaggedHashString(envelopeSchema);
    const label = { confidentiality: ["secret", "vaulted"] };
    const labelHash = taggedHashStringOf(label);
    const docWithLabel = (ref: string) =>
      ({
        op: "set",
        id: "of:label-carrier",
        value: {
          value: { field: "v" },
          cfc: {
            version: 2,
            schemaHash: envelopeHash,
            labelMap: {
              version: 1,
              entries: [{ path: ["field"], label: { $ref: ref } }],
            },
          },
        },
      }) as never;

    // A label reference nothing backs is the same broken closure a
    // dangling schema reference is, and is refused the same way.
    assertThrows(
      () =>
        applyCommit(engine, {
          sessionId: "s:a",
          commit: commit(1, {
            operations: [
              docWithLabel(`cid:${labelHash}`),
              setOp(`cid:${envelopeHash}`, envelopeSchema),
            ],
          }),
        }),
      ProtocolError,
      "references CFC label document",
    );

    // A reference outside the `cid:` namespace can never be backed.
    assertThrows(
      () =>
        applyCommit(engine, {
          sessionId: "s:a",
          commit: commit(2, {
            operations: [
              docWithLabel("of:not-content-addressed"),
              setOp(`cid:${envelopeHash}`, envelopeSchema),
            ],
          }),
        }),
      ProtocolError,
      "outside the cid: namespace",
    );

    // The label document included in the SAME commit backs the reference,
    // its content already verified against its id by the `cid:` rule...
    applyCommit(engine, {
      sessionId: "s:a",
      commit: commit(3, {
        operations: [
          docWithLabel(`cid:${labelHash}`),
          setOp(`cid:${envelopeHash}`, envelopeSchema),
          setOp(`cid:${labelHash}`, label),
        ],
      }),
    });

    // ...and once stored, it backs later envelopes by itself.
    applyCommit(engine, {
      sessionId: "s:a",
      commit: commit(4, {
        operations: [docWithLabel(`cid:${labelHash}`)],
      }),
    });

    // Entries that hold no reference — inline labels, a malformed label,
    // an envelope with no entries array — name no document and pass the
    // scan; the boundary polices backing, not the map's shape.
    applyCommit(engine, {
      sessionId: "s:a",
      commit: commit(40, {
        operations: [{
          op: "set",
          id: "of:inline-carrier",
          value: {
            value: { field: "v" },
            cfc: {
              version: 2,
              schemaHash: envelopeHash,
              labelMap: {
                version: 1,
                entries: [
                  { path: ["field"], label: { confidentiality: ["secret"] } },
                  { path: ["field"], label: "malformed" },
                ],
              },
            },
          },
        } as never, {
          op: "set",
          id: "of:entryless-carrier",
          value: {
            value: { field: "v" },
            cfc: { version: 2, schemaHash: envelopeHash, labelMap: {} },
          },
        } as never],
      }),
    });

    // A document that verifies against its id but is not label-shaped is
    // refused as well: the hash cannot tell a label from any other record,
    // and a reader resolving it would fail closed on every read.
    const malformed = { confidentiality: "secret" };
    const malformedHash = taggedHashStringOf(malformed);
    assertThrows(
      () =>
        applyCommit(engine, {
          sessionId: "s:a",
          commit: commit(5, {
            operations: [
              docWithLabel(`cid:${malformedHash}`),
              setOp(`cid:${malformedHash}`, malformed),
            ],
          }),
        }),
      ProtocolError,
      "does not hold a label",
    );

    // So is one holding a class instance, which shows no own members for a
    // check of members alone to refuse.
    const instance = new FabricBytes(new Uint8Array([1, 2, 3]));
    const instanceHash = taggedHashStringOf(instance);
    assertThrows(
      () =>
        applyCommit(engine, {
          sessionId: "s:a",
          commit: commit(5, {
            operations: [
              docWithLabel(`cid:${instanceHash}`),
              setOp(`cid:${instanceHash}`, instance),
            ],
          }),
        }),
      ProtocolError,
      "does not hold a label",
    );

    // A stored label document whose bytes were changed out of band no
    // longer hashes to its id, and a later envelope naming it is refused:
    // the commit API rejects every `cid:` mutation, so direct database
    // manipulation is the only door left, and this models genuine
    // corruption.
    engine.database.prepare(
      `UPDATE revision SET data = :data, seq = seq + 1 WHERE id = :id`,
    ).run({
      data: encodeMemoryBoundary({ value: { confidentiality: ["forged"] } }),
      id: `cid:${labelHash}`,
    });
    engine.database.prepare(`UPDATE head SET seq = seq + 1 WHERE id = :id`)
      .run({ id: `cid:${labelHash}` });
    assertThrows(
      () =>
        applyCommit(engine, {
          sessionId: "s:a",
          commit: commit(41, {
            operations: [{
              op: "set",
              id: "of:tampered-carrier",
              value: {
                value: { field: "v" },
                cfc: {
                  version: 2,
                  schemaHash: envelopeHash,
                  labelMap: {
                    version: 1,
                    entries: [{
                      path: ["field"],
                      label: { $ref: `cid:${labelHash}` },
                    }],
                  },
                },
              },
            } as never],
          }),
        }),
      ProtocolError,
      "whose stored content does not verify",
    );

    // A patch that lands a reference at the reserved member is collected
    // from the post-patch document like the schema reference is.
    const otherHash = taggedHashStringOf({ confidentiality: ["other"] });
    assertThrows(
      () =>
        applyCommit(engine, {
          sessionId: "s:a",
          commit: commit(6, {
            operations: [
              {
                op: "patch",
                id: "of:label-carrier",
                patches: [{
                  op: "replace",
                  path: "/cfc/labelMap/entries/0/label",
                  value: { $ref: `cid:${otherHash}` },
                }],
              } as never,
            ],
          }),
        }),
      ProtocolError,
      "references CFC label document",
    );
  });
});

test("walks a CFC envelope's schema-document closure transitively", async () => {
  await withEngine((engine) => {
    // A decomposed envelope root references its definitions as
    // `$ref: cid:` members. The closure walk must follow those
    // references — a root without its definition is the same broken
    // closure as missing the root itself.
    const childSchema = {
      type: "string",
      ifc: { confidentiality: ["decomposed"] },
    } as const;
    const childHash = internSchemaAsTaggedHashString(childSchema);
    const rootSchema = {
      type: "object",
      properties: { secret: { $ref: `cid:${childHash}` } },
    } as never;
    const rootHash = internSchemaAsTaggedHashString(rootSchema);
    const carrier = {
      op: "set",
      id: "of:decomposed-envelope-carrier",
      value: {
        value: { secret: "v" },
        cfc: {
          version: 1,
          schemaHash: rootHash,
          labelMap: { version: 1, entries: [] },
        },
      },
    } as never;

    assertThrows(
      () =>
        applyCommit(engine, {
          sessionId: "s:a",
          commit: commit(30, {
            operations: [carrier, setOp(`cid:${rootHash}`, rootSchema)],
          }),
        }),
      ProtocolError,
      "neither included in the commit nor stored in the space",
    );

    applyCommit(engine, {
      sessionId: "s:a",
      commit: commit(31, {
        operations: [
          carrier,
          setOp(`cid:${rootHash}`, rootSchema),
          setOp(`cid:${childHash}`, childSchema),
        ],
      }),
    });
  });
});

test("validates the label documents the label tree of a version-3 CFC envelope references", async () => {
  await withEngine((engine) => {
    const envelopeSchema = { type: "object" } as const;
    const envelopeHash = internSchemaAsTaggedHashString(envelopeSchema);
    const label = { confidentiality: ["secret", "vaulted"] };
    const labelHash = taggedHashStringOf(label);
    const reference = { $ref: `cid:${labelHash}` };
    const REFERENCE = treeNameOf(reference);
    const inline = { confidentiality: ["inline"] };
    const INLINE = treeNameOf(inline);
    const docWithLabels = (
      labels: Record<string, unknown>,
      rows: Record<string, unknown>,
    ) =>
      ({
        op: "set",
        id: "of:label-tree-carrier",
        value: {
          value: { field: "v" },
          cfc: {
            version: 3,
            schemaHash: envelopeHash,
            labelMap: { version: 2, labels, rows },
          },
        },
      }) as never;
    const schemaDoc = setOp(`cid:${envelopeHash}`, envelopeSchema);

    // A reference the tree holds that nothing backs is refused, whether a
    // row names it or not: the tree holds it either way.
    for (const rows of [{ ".field": { k9: REFERENCE } }, {}]) {
      assertThrows(
        () =>
          applyCommit(engine, {
            sessionId: "s:a",
            commit: commit(1, {
              operations: [
                docWithLabels({ [REFERENCE]: reference }, rows),
                schemaDoc,
              ],
            }),
          }),
        ProtocolError,
        "references CFC label document",
      );
    }

    // A reference outside the `cid:` namespace names no hash, so no name
    // it is held under is a start of one.
    assertThrows(
      () =>
        applyCommit(engine, {
          sessionId: "s:a",
          commit: commit(2, {
            operations: [
              docWithLabels(
                {
                  "of:not-content-addressed": {
                    $ref: "of:not-content-addressed",
                  },
                },
                { ".field": { k9: "of:not-content-addressed" } },
              ),
              schemaDoc,
            ],
          }),
        }),
      ProtocolError,
      "no reader can produce labels from (label-name)",
    );

    // The label document in the same commit backs the reference, and backs
    // a later envelope once stored. Rows that hold one name stand for one
    // document.
    applyCommit(engine, {
      sessionId: "s:a",
      commit: commit(3, {
        operations: [
          docWithLabels(
            { [REFERENCE]: reference, [INLINE]: inline },
            { ".field": { k9: REFERENCE, k26: INLINE }, k25: REFERENCE },
          ),
          schemaDoc,
          setOp(`cid:${labelHash}`, label),
        ],
      }),
    });
    applyCommit(engine, {
      sessionId: "s:a",
      commit: commit(4, {
        operations: [
          docWithLabels({ [REFERENCE]: reference }, {
            ".field": { k9: REFERENCE },
          }),
        ],
      }),
    });
    expect(
      (read(engine, { id: "of:label-tree-carrier" } as never) as {
        cfc: { labelMap: unknown };
      }).cfc.labelMap,
    ).toEqual({
      version: 2,
      labels: { [REFERENCE]: reference },
      rows: { ".field": { k9: REFERENCE } },
    });
  });
});

/** What the store's refusal of an unreadable version-3 label map says. */
const UNREADABLE_TREE =
  "version-3 CFC label map no reader can produce labels from";

/**
 * A document whose version-3 CFC envelope gives its member `n` one label,
 * with the commits one session makes to it. `set` writes the document with
 * the given label map, and `patch` patches it.
 */
const labelTreeCarrier = (engine: Engine) => {
  const id = "of:label-tree-shape-carrier";
  const inline = { confidentiality: ["secret"] };
  const INLINE = treeNameOf(inline);
  const checked = { integrity: ["checked"] };
  const CHECKED = treeNameOf(checked);
  const tree = {
    version: 2,
    labels: { [INLINE]: inline },
    rows: { ".n": { k9: INLINE } },
  };
  let localSeq = 1;
  const write = (operation: Record<string, unknown>) =>
    applyCommit(engine, {
      sessionId: "s:a",
      commit: commit(localSeq++, { operations: [operation as never] }),
    });
  const set = (labelMap: unknown) =>
    write({
      op: "set",
      id,
      value: { value: { n: 3 }, cfc: { version: 3, labelMap } },
    });
  const patch = (patches: unknown[]) => write({ op: "patch", id, patches });
  const storedLabelMapOf = (document: string) =>
    (read(engine, { id: document } as never) as { cfc: { labelMap: unknown } })
      .cfc.labelMap;
  return {
    id,
    inline,
    INLINE,
    checked,
    CHECKED,
    tree,
    write,
    set,
    patch,
    storedLabelMapOf,
  };
};

test("throws on a set of a document whose version-3 CFC label map no reader can produce labels from, naming the rule the map breaks", async () => {
  await withEngine((engine) => {
    const { inline, INLINE, CHECKED, tree, set } = labelTreeCarrier(engine);
    const withHole = [INLINE, INLINE, INLINE];
    delete withHole[1];
    let nested: unknown = "clause";
    for (let level = 0; level < 100; level++) nested = [nested];

    // The name a row holds stands for a label of the document's own
    // `labels`, and is admitted as the label it names.
    set(tree);

    // In turn: a row naming no label of the tree, a row holding a list of
    // one name, a row holding a list with no name at an index, a node
    // member that is neither a child node nor a row, a row kind no number
    // denotes, a number and a string held as labels, a label that nests
    // deeper than a tree holds one, a label under a name that is not a
    // start of its content hash, under one shorter than 8 characters, a
    // tree holding a list of entries beside its rows, a list of entries, a
    // table of indexes, and no label map.
    for (
      const [labelMap, defect] of [
        [{ ...tree, rows: { ".n": { k9: CHECKED } } }, "tree-row"],
        [{ ...tree, rows: { ".n": { k9: [INLINE] } } }, "tree-row"],
        [{ ...tree, rows: { ".n": { k9: withHole } } }, "tree-row"],
        [{ ...tree, rows: { n: { k9: INLINE } } }, "tree-node"],
        [{ ...tree, rows: { ".n": { k62: INLINE } } }, "tree-node"],
        [{ ...tree, labels: { [INLINE]: 0 } }, "entry-label"],
        [
          { ...tree, labels: { [INLINE]: inline, other: "label" } },
          "entry-label",
        ],
        [
          {
            ...tree,
            labels: { [INLINE]: inline, deepdeep: { confidentiality: nested } },
          },
          "entry-label",
        ],
        [
          { ...tree, labels: { [INLINE]: inline, [CHECKED]: inline } },
          "label-name",
        ],
        [
          {
            ...tree,
            labels: { [INLINE.slice(0, 7)]: inline },
            rows: { ".n": { k9: INLINE.slice(0, 7) } },
          },
          "label-name",
        ],
        [{ ...tree, entries: [{ path: 0, label: 0 }] }, "label-map"],
        [
          { version: 1, entries: [{ path: ["n"], label: inline }] },
          "label-map",
        ],
        [
          { version: 2, labels: [inline], paths: [], entries: [[-1, 9, 0]] },
          "label-map",
        ],
        [undefined, "label-map"],
      ] as const
    ) {
      assertThrows(
        () => set(labelMap),
        ProtocolError,
        `${UNREADABLE_TREE} (${defect})`,
      );
    }
  });
});

test("throws on a patch that leaves a version-3 CFC label map no reader can produce labels from, and stores nothing of it", async () => {
  await withEngine((engine) => {
    const { id, INLINE, checked, CHECKED, tree, set, patch, storedLabelMapOf } =
      labelTreeCarrier(engine);
    set(tree);

    // In turn, a patch that: removes the label a row names, moves a number
    // of the document's value into a label or a row, points a row at a
    // name the tree does not hold, adds a label under a name that is not a
    // start of its content hash, adds a member the tree form does not
    // define, or puts a list of entries in the tree's place.
    for (
      const patches of [
        [{ op: "remove", path: `/cfc/labelMap/labels/${INLINE}` }],
        [{
          op: "move",
          from: "/value/n",
          path: `/cfc/labelMap/labels/${INLINE}`,
        }],
        [{ op: "move", from: "/value/n", path: "/cfc/labelMap/rows/.n/k9" }],
        [{ op: "replace", path: "/cfc/labelMap/rows/.n/k9", value: CHECKED }],
        [{ op: "add", path: "/cfc/labelMap/labels/checked", value: checked }],
        [{ op: "add", path: "/cfc/labelMap/entries", value: [] }],
        [{ op: "replace", path: "/cfc/version", value: 3 }, {
          op: "replace",
          path: "/cfc/labelMap",
          value: { version: 1, entries: [] },
        }],
      ]
    ) assertThrows(() => patch(patches), ProtocolError, UNREADABLE_TREE);

    expect(storedLabelMapOf(id)).toEqual(tree);
  });
});

test("stores the version-3 CFC label map a patch leaves by adding a label and a row that names it", async () => {
  await withEngine((engine) => {
    const {
      id,
      inline,
      INLINE,
      checked,
      CHECKED,
      tree,
      set,
      patch,
      storedLabelMapOf,
    } = labelTreeCarrier(engine);
    set(tree);

    patch([
      {
        op: "add",
        path: `/cfc/labelMap/labels/${CHECKED}`,
        value: checked,
      },
      { op: "add", path: "/cfc/labelMap/rows/k24", value: CHECKED },
    ]);

    expect(storedLabelMapOf(id)).toEqual({
      version: 2,
      labels: { [INLINE]: inline, [CHECKED]: checked },
      rows: { ".n": { k9: INLINE }, k24: CHECKED },
    });
  });
});

test("stores a write that leaves a stored defective version-3 CFC label map as it is or repairs it, and throws on one that changes it to another defective map", async () => {
  // A document stored with a tree whose row names no label stays writable
  // while a write leaves that tree as stored, as one stored with a numeric
  // label does. Its one revision is rewritten in place to stand for a tree
  // stored before commit admission refused it.

  await withEngine((engine) => {
    const { tree, write, storedLabelMapOf } = labelTreeCarrier(engine);
    const id = "of:stored-dangling-tree";
    const dangling = { ...tree, rows: { ".n": { k9: "missing" } } };
    const document = (n: number, labelMap: typeof tree) => ({
      value: { n },
      cfc: { version: 3, labelMap },
    });
    write({ op: "set", id, value: document(3, tree) });
    engine.database.prepare(
      `UPDATE revision SET data = :data WHERE id = :id`,
    ).run({ data: encodeMemoryBoundary(document(3, dangling)), id });
    evictDocumentCacheEntries(engine, Number.MAX_SAFE_INTEGER);

    write({ op: "set", id, value: document(4, dangling) });
    write({
      op: "patch",
      id,
      patches: [{
        op: "add",
        path: "/cfc/stampPlacement",
        value: "committed",
      }],
    });
    expect(storedLabelMapOf(id)).toEqual(dangling);
    assertThrows(
      () =>
        write({
          op: "set",
          id,
          value: document(4, {
            ...dangling,
            rows: { ".n": { k9: "other" } },
          }),
        }),
      ProtocolError,
      UNREADABLE_TREE,
    );
    write({ op: "set", id, value: document(4, tree) });
    expect(storedLabelMapOf(id)).toEqual(tree);
  });
});

test("stores a write that leaves as it is a stored defective version-3 CFC label map holding a label reference nothing backs", async () => {
  // A defective tree produces no labels for any reader, so the store asks
  // for no label document on its account. In turn, the stored tree holds a
  // reference outside the `cid:` namespace, and a `cid:` reference to a
  // document the space does not hold beside a row that names no label. Its
  // one revision is rewritten in place to stand for a tree stored before
  // commit admission refused it.

  await withEngine((engine) => {
    const { tree, write, storedLabelMapOf } = labelTreeCarrier(engine);
    const unbacked = `cid:${
      storedCfcLabelHash({ confidentiality: ["stored-nowhere"] })
    }`;
    const trees = [
      ["of:stored-foreign-reference-tree", {
        version: 2,
        labels: { "of:elsewhere": { $ref: "of:elsewhere" } },
        rows: { ".n": { k9: "of:elsewhere" } },
      }],
      ["of:stored-unbacked-reference-tree", {
        version: 2,
        labels: { ...tree.labels, unbacked: { $ref: unbacked } },
        rows: { ".n": { k9: "missing" } },
      }],
    ] as const;
    const document = (
      n: number,
      labelMap: typeof tree | typeof trees[number][1],
    ) => ({ value: { n }, cfc: { version: 3, labelMap } });
    for (const [id, defective] of trees) {
      write({ op: "set", id, value: document(3, tree) });
      engine.database.prepare(
        `UPDATE revision SET data = :data WHERE id = :id`,
      ).run({ data: encodeMemoryBoundary(document(3, defective)), id });
      evictDocumentCacheEntries(engine, Number.MAX_SAFE_INTEGER);

      write({ op: "set", id, value: document(4, defective) });
      write({
        op: "patch",
        id,
        patches: [{
          op: "add",
          path: "/cfc/stampPlacement",
          value: "committed",
        }],
      });

      expect(storedLabelMapOf(id)).toEqual(defective);
    }
  });
});

test("throws on a numeric label in a list of entries held beside the members of a tree, in an envelope that is not of version 3", async () => {
  // The envelope's version decides which rule a label map is held to: one
  // that is not of version 3 is held to the rule for a list, whatever
  // members of a tree it holds as well.

  await withEngine((engine) => {
    const { write } = labelTreeCarrier(engine);

    assertThrows(
      () =>
        write({
          op: "set",
          id: "of:other-carrier",
          value: {
            value: {},
            cfc: {
              version: 2,
              labelMap: {
                version: 1,
                entries: [{ path: ["n"], label: 0 }],
                labels: {},
                rows: {},
              },
            },
          },
        }),
      ProtocolError,
      "numeric CFC label-map label",
    );
  });
});

test("throws on a commit that changes which label a name of a stored version-3 CFC label map stands for", async () => {
  // The two labels' content hashes share their first 8 characters and
  // differ in the ninth, found by hashing labels of this shape until two
  // agreed. A tree holding either under those 8 characters is one every
  // reader reads.

  await withEngine((engine) => {
    const id = "of:shared-name-carrier";
    const first = { confidentiality: ["collision-9045197"] };
    const second = { confidentiality: ["collision-31026853"] };
    const SHARED = "eGl5O3rb";
    expect(treeNameOf(first)).toBe(SHARED);
    expect(treeNameOf(second)).toBe(SHARED);
    const LONGER = (storedCfcLabelHash(second) as string).slice(0, 16);
    const document = (
      labels: Record<string, unknown>,
      rows: Record<string, unknown>,
    ) => ({
      value: { n: 3 },
      cfc: { version: 3, labelMap: { version: 2, labels, rows } },
    });
    let localSeq = 1;
    const write = (...operations: Record<string, unknown>[]) =>
      applyCommit(engine, {
        sessionId: "s:a",
        commit: commit(localSeq++, { operations: operations as never }),
      });
    const set = (
      labels: Record<string, unknown>,
      rows: Record<string, unknown>,
    ) => write({ op: "set", id, value: document(labels, rows) });
    const storedLabelMap = () =>
      (read(engine, { id } as never) as { cfc: { labelMap: unknown } }).cfc
        .labelMap;
    const refusal =
      `changes which label the name \`${SHARED}\` stands for in the CFC label map of document ${id}`;
    const rows = { ".n": { k9: SHARED } };

    set({ [SHARED]: first }, rows);

    // The other label under the stored name, by a set and by a patch, alone
    // and beside a row that would name it.
    assertThrows(() => set({ [SHARED]: second }, rows), ProtocolError, refusal);
    assertThrows(
      () => set({ [SHARED]: second }, { ...rows, k24: SHARED }),
      ProtocolError,
      refusal,
    );
    assertThrows(
      () =>
        write({
          op: "patch",
          id,
          patches: [{
            op: "replace",
            path: `/cfc/labelMap/labels/${SHARED}`,
            value: second,
          }],
        }),
      ProtocolError,
      refusal,
    );
    expect(storedLabelMap()).toEqual({
      version: 2,
      labels: { [SHARED]: first },
      rows,
    });

    // The other label under a longer start of its hash is admitted beside
    // the stored one, by a set and by a patch of the two members it adds.
    set({ [SHARED]: first, [LONGER]: second }, { ...rows, k24: LONGER });
    set({ [SHARED]: first }, rows);
    write({
      op: "patch",
      id,
      patches: [
        { op: "add", path: `/cfc/labelMap/labels/${LONGER}`, value: second },
        { op: "add", path: "/cfc/labelMap/rows/k24", value: LONGER },
      ],
    });
    expect(storedLabelMap()).toEqual({
      version: 2,
      labels: { [SHARED]: first, [LONGER]: second },
      rows: { ...rows, k24: LONGER },
    });

    // The stored label keeps its name when a commit holds it by reference
    // to its label document, and when a later one holds it inline again.
    const reference = { $ref: `cid:${taggedHashStringOf(first)}` };
    write(
      { op: "set", id, value: document({ [SHARED]: reference }, rows) },
      setOp(`cid:${taggedHashStringOf(first)}`, first),
    );
    set({ [SHARED]: first }, rows);

    // A name stands for its label for as long as the map holds the name: a
    // commit that leaves the name out frees it, and a later commit may give
    // it to the other label.
    set({ [LONGER]: second }, { ".n": { k9: LONGER } });
    set({ [SHARED]: second }, rows);
    assertThrows(() => set({ [SHARED]: first }, rows), ProtocolError, refusal);
    expect(storedLabelMap()).toEqual({
      version: 2,
      labels: { [SHARED]: second },
      rows,
    });
  });
});

test("refuses a document whose CFC label map holds a numeric whole-field label or path", async () => {
  await withEngine((engine) => {
    const id = "of:numeric-label-carrier";
    const carrier = (entry: Record<string, unknown>) =>
      ({
        op: "set",
        id,
        value: {
          value: { n: 3 },
          cfc: { version: 1, labelMap: { version: 1, entries: [entry] } },
        },
      }) as never;
    const inline = { confidentiality: ["secret"], integrity: [] };
    applyCommit(engine, {
      sessionId: "s:a",
      commit: commit(1, {
        operations: [carrier({ path: ["n"], label: inline })],
      }),
    });
    let localSeq = 2;
    const patch = (patches: unknown[]) =>
      applyCommit(engine, {
        sessionId: "s:a",
        commit: commit(localSeq++, {
          operations: [{ op: "patch", id, patches }],
        }),
      });

    // Request parsing cannot see the number a `move` or an `increment`
    // produces at a label position: only the post-patch document shows it.
    for (
      const [field, patches] of [
        ["label", [{
          op: "move",
          from: "/value/n",
          path: "/cfc/labelMap/entries/0/label",
        }]],
        ["label", [
          { op: "remove", path: "/cfc/labelMap/entries/0/label" },
          { op: "increment", path: "/cfc/labelMap/entries/0/label", by: 2 },
        ]],
        ["path", [{
          op: "move",
          from: "/value/n",
          path: "/cfc/labelMap/entries/0/path",
        }]],
        ["path", [
          { op: "remove", path: "/cfc/labelMap/entries/0/path" },
          { op: "increment", path: "/cfc/labelMap/entries/0/path", by: 1 },
        ]],
      ] as const
    ) {
      assertThrows(
        () => patch([...patches]),
        ProtocolError,
        `numeric CFC label-map ${field}`,
      );
    }
    // A set carrying the number is refused at the same point, whatever the
    // request parser made of it.
    assertThrows(
      () =>
        applyCommit(engine, {
          sessionId: "s:a",
          commit: commit(localSeq++, {
            operations: [carrier({ path: ["n"], label: 0 })],
          }),
        }),
      ProtocolError,
      "numeric CFC label-map label",
    );
    // Nothing a refused commit staged reached the store.
    assertEquals(
      (read(engine, { id } as never) as { cfc: unknown }).cfc,
      {
        version: 1,
        labelMap: { version: 1, entries: [{ path: ["n"], label: inline }] },
      },
    );
    // Rewriting the label with an object stays admitted, so a stored number
    // can be repaired by the same patch path that is refused above.
    patch([{
      op: "replace",
      path: "/cfc/labelMap/entries/0/label",
      value: { confidentiality: ["repaired"], integrity: [] },
    }]);
  });
});

test("keeps a document stored with a numeric label writable while a write leaves its label map as stored", async () => {
  await withEngine((engine) => {
    const inline = { confidentiality: ["secret"], integrity: [] };
    const document = (
      version: number,
      ...labels: (number | typeof inline)[]
    ) => ({
      value: { n: 1 },
      cfc: {
        version,
        labelMap: {
          version: 1,
          entries: labels.map((label, i) => ({ path: [`f${i}`], label })),
        },
      },
    });
    let localSeq = 1;
    const write = (operation: Record<string, unknown>) =>
      applyCommit(engine, {
        sessionId: "s:a",
        commit: commit(localSeq++, { operations: [operation as never] }),
      });
    const id = "of:stored-numeric-label";
    const cid = `cid:${taggedHashStringOf({ n: 1 })}`;
    for (const target of [id, cid]) {
      write({ op: "set", id: target, value: document(1, inline) });
      // Rewritten in place to stand for a number stored before commit
      // admission refused one.
      engine.database.prepare(
        `UPDATE revision SET data = :data WHERE id = :id`,
      ).run({ data: encodeMemoryBoundary(document(1, 3)), id: target });
    }
    evictDocumentCacheEntries(engine, Number.MAX_SAFE_INTEGER);
    // Writes that leave the label map as stored are admitted: a set of the
    // content-addressed document as stored, a set that changes only other
    // fields, and a metadata patch beside the label map.
    write({ op: "set", id: cid, value: document(1, 3) });
    write({ op: "set", id, value: document(2, 3) });
    write({
      op: "patch",
      id,
      patches: [{ op: "replace", path: "/cfc/version", value: 4 }],
    });
    // A write that changes the label map is checked whole, the stored
    // number included.
    for (
      const operation of [
        { op: "set", id, value: document(4, 3, inline) },
        {
          op: "patch",
          id,
          patches: [{
            op: "add",
            path: "/cfc/labelMap/entries/-",
            value: { path: ["f1"], label: inline },
          }],
        },
      ]
    ) {
      assertThrows(
        () => write(operation),
        ProtocolError,
        "numeric CFC label-map label",
      );
    }
    // Within one commit, a set is compared with what an earlier operation
    // staged: here a repair, so the number the set restores is refused.
    assertThrows(
      () =>
        applyCommit(engine, {
          sessionId: "s:a",
          commit: commit(localSeq++, {
            operations: [
              {
                op: "patch",
                id,
                patches: [{
                  op: "replace",
                  path: "/cfc/labelMap/entries/0/label",
                  value: inline,
                }],
              },
              { op: "set", id, value: document(5, 3) },
            ] as never,
          }),
        }),
      ProtocolError,
      "numeric CFC label-map label",
    );
    // A write that replaces the number repairs the document.
    write({ op: "set", id, value: document(6, inline) });
  });
});

test("refuses a document whose CFC label carries a reserved schema reference, however the reference got there", async () => {
  await withEngine((engine) => {
    const id = "of:reserved-label-carrier";
    const reserved = linkRefFrom({
      id: "of:policy",
      path: [],
      schema: "schema-ref@2:missing",
    });
    const inline = linkRefFrom({ id: "of:policy", path: [], schema: true });
    const carrier = (label: unknown, stash: unknown = undefined) =>
      ({
        op: "set",
        id,
        value: {
          value: { stash },
          cfc: {
            version: 1,
            labelMap: { version: 1, entries: [{ path: ["stash"], label }] },
          },
        },
      }) as never;
    // A set carrying the reference in a label is refused outright.
    assertThrows(
      () =>
        applyCommit(engine, {
          sessionId: "s:a",
          commit: commit(1, {
            operations: [carrier({ evidence: reserved })],
          }),
        }),
      ProtocolError,
      "reserved wire schema reference",
    );
    // Nor can one be stashed in application data for a later move: the
    // reference is refused at every position of the stored document, so no
    // patch form can relocate one into a label.
    assertThrows(
      () =>
        applyCommit(engine, {
          sessionId: "s:a",
          commit: commit(2, {
            operations: [carrier({ evidence: inline }, { evidence: reserved })],
          }),
        }),
      ProtocolError,
      "reserved wire schema reference",
    );
    applyCommit(engine, {
      sessionId: "s:a",
      commit: commit(3, {
        operations: [carrier({ evidence: inline })],
      }),
    });
    assertThrows(
      () =>
        applyCommit(engine, {
          sessionId: "s:a",
          commit: commit(4, {
            operations: [{
              op: "patch",
              id,
              patches: [{
                op: "replace",
                path: "/cfc/labelMap/entries/0/label",
                value: { evidence: reserved },
              }],
            }],
          }),
        }),
      ProtocolError,
      "reserved wire schema reference",
    );
    assertEquals(
      (read(engine, { id } as never) as { cfc: unknown }).cfc,
      {
        version: 1,
        labelMap: {
          version: 1,
          entries: [{ path: ["stash"], label: { evidence: inline } }],
        },
      },
    );
    // Rewriting a label with self-contained content stays admitted.
    applyCommit(engine, {
      sessionId: "s:a",
      commit: commit(5, {
        operations: [{
          op: "patch",
          id,
          patches: [{
            op: "replace",
            path: "/cfc/labelMap/entries/0/label",
            value: { confidentiality: ["repaired"], integrity: [] },
          }],
        }],
      }),
    });
  });
});
