import { toFileUrl } from "@std/path";
import { internSchemaAsTaggedHashString } from "@commonfabric/data-model-schema";
import { applyCommit, close, open, read } from "@commonfabric/memory/v2/engine";
import type { EntityDocument } from "@commonfabric/memory/v2";
import type { SourceSpace } from "../source.ts";

const topicSchema = {
  type: "object",
  properties: { title: { type: "string" }, body: { type: "string" } },
} as const;
const schema = "cid:" + internSchemaAsTaggedHashString(topicSchema);
const otherSchema = "cid:" + internSchemaAsTaggedHashString(true);
export const map: SourceSpace = {
  space: "did:key:rehearsal",
  maps: [{
    identity: "topic-source",
    symbol: "default",
    argumentSchema: schema,
    kind: "topic",
  }],
};
const label = {
  version: 2,
  schemaHash: schema.slice(4),
  labelMap: {
    version: 1,
    entries: [{ path: [], origin: "declared", label: {} }],
  },
};

export async function seed(path: string) {
  const engine = await open({ url: toFileUrl(path) });
  try {
    const operations: { op: "set"; id: string; value: EntityDocument }[] = [
      { op: "set", id: schema, value: { value: topicSchema } },
      { op: "set", id: otherSchema, value: { value: true } },
    ];
    for (
      const name of [
        "plain",
        "unlabeled",
        "protected",
        "unlisted",
        "wrong-schema",
        "unlabeled-piece",
        "linked-title",
      ]
    ) {
      const argument = "input/" + name;
      const arg: EntityDocument = {
        value: {
          title: name,
          body: '{"/":"an ordinary string"}',
          comments: [],
        },
        cfc: label,
      };
      const piece: EntityDocument = {
        argument: {
          "/": {
            "link@1": {
              id: argument,
              path: [],
              schema: { $ref: name === "wrong-schema" ? otherSchema : schema },
            },
          },
        },
        patternIdentity: {
          identity: name === "unlisted" ? "other" : "topic-source",
          symbol: "default",
        },
        cfc: label,
        value: {},
      };
      if (name === "unlabeled") delete arg.cfc;
      if (name === "unlabeled-piece") delete piece.cfc;
      if (name === "protected") {
        arg.cfc = {
          ...label,
          labelMap: {
            version: 1,
            entries: [
              { path: [], origin: "declared", label: {} },
              {
                path: ["body"],
                origin: "declared",
                label: { confidentiality: ["test"] },
              },
            ],
          },
        };
      }
      if (name === "linked-title") {
        arg.value = {
          title: { "/": { "link@1": { id: "other" } } },
          body: "text",
        };
      }
      operations.push(
        { op: "set" as const, id: "piece/" + name, value: piece },
        { op: "set" as const, id: argument, value: arg },
      );
    }
    applyCommit(engine, {
      sessionId: "seed",
      principal: "did:key:rehearsal",
      commit: {
        localSeq: 1,
        reads: { confirmed: [], pending: [] },
        operations,
      },
    });
    return read(engine, { id: "input/plain" });
  } finally {
    await close(engine);
  }
}

if (import.meta.main) {
  const [path] = Deno.args;
  // Reserve a fresh destination before creating the original-format database.
  using _newFile = await Deno.open(path, { write: true, createNew: true });
  const original = await seed(path);
  console.log(JSON.stringify({ map, original }));
}
