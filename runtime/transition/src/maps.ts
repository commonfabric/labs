/** Reviewed source projections from durable cells to ordinary events. */

import {
  type FabricValue,
  isFabricPlainObject,
} from "@commonfabric/data-model";
import type { decodeExecutablePlan } from "@commonfabric/pattern-compiler";

import { FrameWriter } from "@commonfabric/row-client/protocol";
import { decodedLinkOf, getAtPath } from "@commonfabric/state-inspector";

import type { TransitionIdentity } from "./identity.ts";

/** A committed reference in this installation. */
export interface Reference {
  id: string;
  relation: number;
}

/** Only explicit reference columns can consume a minted identifier. */
export type Argument = string | boolean | Reference | readonly Argument[] | {
  record: readonly Argument[];
};

/** Context scoped to one source space and its corresponding new space. */
export interface Resolution {
  topic(id: string): Reference | undefined;
  identities: ReadonlyMap<string, TransitionIdentity>;
}

/** Source paths and target projection positions are independent of event order. */
export interface CarryMap {
  kind: string;
  pattern: string;
  verb: string;
  view: string;
  fields: Readonly<
    Record<
      string,
      {
        path: string[];
        column: number;
        continuationColumn?: number;
        type?: "topic" | "principal";
      }
    >
  >;
  issuerColumn?: number;
  personal?: boolean;
  arguments(
    fields: Readonly<Record<string, string>>,
    topic?: Reference,
  ): readonly Argument[];
}

/** Splits a long body at the wire codec's UTF-16 field limit. */
function parts(text: string) {
  const chunks: string[] = [];
  let start = 0;
  while (start + 32768 < text.length) {
    let end = start + 32768;
    if (text.codePointAt(end - 1)! > 0xffff) end--;
    chunks.push(text.slice(start, end));
    start = end;
  }
  chunks.push(text.slice(start));
  const [first, ...continuation] = chunks;
  return { first, continuation };
}

/** Map selection requires both an inventory match and an explicit carry list. */
export const carryMaps: readonly CarryMap[] = [
  {
    kind: "topics",
    pattern: "topics",
    verb: "file",
    view: "topics",
    fields: {
      author: { path: ["createdBy", "name"], column: 0 },
      body: { path: ["body"], column: 1, continuationColumn: 2 },
      title: { path: ["title"], column: 5 },
    },
    issuerColumn: 3,
    arguments({ author, body, title }) {
      const { first, continuation } = parts(body);
      return [[{ record: [author, first, continuation, title] }]];
    },
  },
  {
    kind: "comments",
    pattern: "topics",
    verb: "comment",
    view: "comments",
    fields: {
      author: { path: ["author", "name"], column: 0 },
      text: { path: ["body"], column: 3, continuationColumn: 1 },
      topic: { path: ["topic"], column: 4, type: "topic" },
    },
    issuerColumn: 2,
    arguments({ author, text }, topic) {
      if (!topic) throw new TypeError("Missing parent topic");
      const { first, continuation } = parts(text);
      return [[{ record: [author, continuation, false, first, topic] }]];
    },
  },
  {
    kind: "lunch-poll",
    pattern: "lunch-poll",
    verb: "addOption",
    view: "options",
    fields: { title: { path: ["title"], column: 0 } },
    arguments: ({ title }) => [{ record: [title] }],
  },
  {
    kind: "fabrichat",
    pattern: "fabrichat",
    verb: "submit",
    view: "messages",
    fields: {
      name: { path: ["name"], column: 0 },
      text: { path: ["text"], column: 1 },
    },
    arguments: ({ name, text }) => [name, text],
  },
  {
    kind: "fabrichat",
    pattern: "notes",
    personal: true,
    verb: "deliver",
    view: "notes",
    fields: {
      name: { path: ["name"], column: 0 },
      recipient: { path: ["recipient"], column: 1, type: "principal" },
      text: { path: ["text"], column: 2 },
    },
    arguments: ({ name, recipient, text }) => [name, recipient, text],
  },
];

/** Maps selected fields, leaving text and every undeclared path inert. */
export function project(
  map: CarryMap,
  value: FabricValue,
  resolution: Resolution,
  parent?: string,
  person?: string,
) {
  if (!isFabricPlainObject(value)) throw new TypeError("Expected a record");
  const fields: Record<string, string> = Object.create(null);
  let topic: Reference | undefined;
  for (const [name, field] of Object.entries(map.fields)) {
    let raw = getAtPath(value, field.path);
    if (name === "author" && raw === undefined) {
      raw = value[field.path[0] + "Name"];
    }
    if (field.type === "topic" && parent) raw = parent;
    if (field.type === "topic") {
      const link = decodedLinkOf(raw);
      const id = typeof raw === "string"
        ? raw
        : link && !link.space && !link.path?.length && !link.scope
        ? link.id
        : undefined;
      topic = id ? resolution.topic(id) : undefined;
      if (!topic) return { reason: "missing-reference" } as const;
      fields[name] = topic.id;
      continue;
    }
    if (field.type === "principal" && person !== undefined) {
      if (raw !== undefined && raw !== person) {
        return { reason: "unmapped-label" } as const;
      }
      raw = person;
    }
    if (typeof raw !== "string") throw new TypeError("Expected text");
    if (field.type === "principal") {
      const person = resolution.identities.get(raw);
      if (!person || !("did" in person)) return { reason: "unbound" } as const;
      fields[name] = person.did;
    } else fields[name] = raw;
  }
  return { fields, topic };
}

/**
 * Requires agreement with the installed handler at every position. In
 * particular, a text argument cannot reach a reference-typed input.
 */
export function encodeArguments(
  args: readonly Argument[],
  plan: ReturnType<typeof decodeExecutablePlan>,
  input: number,
) {
  const writer = new FrameWriter("payload");
  function record(fields: readonly Argument[], id: number) {
    const type = plan.types[id];
    if (
      (type.variant !== "Row" && type.variant !== "Record") ||
      type.fields.size !== fields.length
    ) throw new TypeError("Unexpected argument record");
    writer.u32(fields.length);
    fields.forEach((value, index) => {
      const field = type.fields.get(index);
      if (!field) throw new TypeError("Unknown argument field");
      writer.u32(index);
      write(value, field.ty);
    });
  }
  function write(value: Argument, id: number): void {
    const type = plan.types[id];
    if (typeof value === "string" && type.variant === "Principal") {
      writer.u8(23);
      writer.text(value);
    } else if (typeof value === "string" && type.variant === "String") {
      writer.u8(4);
      writer.text(value);
    } else if (typeof value === "boolean" && type.variant === "Bool") {
      writer.u8(1);
      writer.bool(value);
    } else if (typeof value !== "object") {
      throw new TypeError("Unexpected scalar argument");
    } else if ("record" in value) {
      writer.u8(9);
      record(value.record, id);
    } else if ("relation" in value) {
      if (
        type.variant !== "Reference" || type.kind.variant !== "RowRef" ||
        type.kind.rowType !== plan.relations.get(value.relation)?.rowType
      ) throw new TypeError("Unexpected reference");
      writer.u8(10);
      writer.u32(value.relation);
      writer.bytes(Uint8Array.fromHex(value.id));
    } else {
      if (type.variant !== "Array") {
        throw new TypeError("Unexpected array argument");
      }
      writer.u8(8);
      writer.list(value, (item) => write(item, type.element));
    }
  }
  record(args, input);
  return writer.finish();
}
