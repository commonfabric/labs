/** Inventory of legacy Topic result schemas and their durable arguments. */

import {
  type FabricValue,
  isFabricPlainObject,
} from "@commonfabric/data-model";
import { aclDocId, isACL } from "@commonfabric/memory/acl";
import {
  decodedLinkOf,
  type EntityDocument,
} from "@commonfabric/state-inspector";

import type { Declaration, Observer } from "./source.ts";

/** Module digests and canonical result schema hashes for UI results. */
export const topicViews: Declaration[] = [
  [
    "KpRwaUCitH37wbcxsBF-J70m9rzJzO6s0g54p6USeeU",
    "fid1:v2FhFEtXzeBVYkboCYCAFr4oxpgl0T_JMp6rt4v3mAo",
  ],
  [
    "Hdi0ptIRva7gMe3Rycaq_NSQeerjl5WopFveE5NtGgE",
    "fid1:PWIhFB61SLM21p_mje92mhEOwnYv0hoS5ziYbfvtcMk",
  ],
  [
    "tqVgIidKF7sb17mZr1COtvaviFLAUPCQjcRd17YOC1Y",
    "fid1:v2FhFEtXzeBVYkboCYCAFr4oxpgl0T_JMp6rt4v3mAo",
  ],
  [
    "CGnFYIa2-TCOPGdflVLfXCLy7D7FISanVS-w9rFNZLI",
    "fid1:UrsUCECnVQJG5nbK16IIhegqLmbSsBkKjgYE5n6UL_U",
  ],
].map(([pattern, schemaHash]) => ({
  pattern,
  schemaHash,
  kind: "topic-view",
  state: "view",
}));

/** UTF-16 lengths and whitespace classes for an independent synthetic load. */
export interface TextSize {
  length: number;
  blank: boolean;
  trimmed: boolean;
}

interface PostSize {
  author: TextSize;
  body: TextSize;
}

/** A topic and its current list of comments, without identifiers or text. */
export interface ThreadSize extends PostSize {
  title: TextSize;
  comments: PostSize[];
}

function size(value: FabricValue) {
  if (typeof value !== "string") return;
  const trimmed = value.trim();
  return { length: value.length, blank: !trimmed, trimmed: trimmed !== value };
}

function post(value: FabricValue, field: "author" | "createdBy") {
  if (!isFabricPlainObject(value)) return;
  const person = value[field];
  const author = size(
    isFabricPlainObject(person) ? person.name : value[field + "Name"],
  );
  const body = size(value.body);
  if (author && body) return { author, body };
}

function counts() {
  return {
    carried: 0,
    skipped: 0,
    refused: 0,
    missingLabels: 0,
    unmappedLabels: 0,
    incompatible: 0,
    missingReferences: 0,
  };
}

/** The pinned layouts have no approved label map for detached arguments. */
function excluded(
  bucket: ReturnType<typeof counts>,
  doc: EntityDocument | undefined,
  valid: boolean,
) {
  bucket.skipped++;
  if (!doc) {
    bucket.missingReferences++;
    return;
  }
  if (doc.cfc === undefined) bucket.missingLabels++;
  bucket.unmappedLabels++;
  if (!valid) bucket.incompatible++;
}

/** Follows only local, whole-cell links at declared positions. */
function local(value: FabricValue, space: string) {
  const ref = decodedLinkOf(value);
  if (
    ref && !ref.path?.length && (!ref.space || ref.space === space) &&
    (!ref.scope || ref.scope === "space")
  ) return ref.id;
}

/** Profiles the full scan even when only a few threads are benchmarked. */
export function topicInventory(legacy: string, limit?: number) {
  const topics = counts(), comments = counts();
  const stats = {
    documents: 0,
    history: 0,
    acl: false,
    withCfc: 0,
    session: 0,
    unsupportedScope: 0,
    incompatible: 0,
    unclassified: 0,
    deleted: 0,
    views: 0,
    inline: 0,
    linked: 0,
    topics,
    comments,
  };
  const threads: ThreadSize[] = [];
  const observe: Observer = (row, read) => {
    stats.documents++;
    stats.history += row.history;
    if (row.reason === "incompatible") stats.incompatible++;
    if (row.reason === "unclassified") stats.unclassified++;
    if (row.reason === "deleted") stats.deleted++;
    if (row.reason === "session") stats.session++;
    if (row.reason === "unsupported-scope") stats.unsupportedScope++;
    if (row.document?.cfc !== undefined) stats.withCfc++;
    if (row.scope !== "space") return;
    if (row.id === aclDocId(legacy)) stats.acl = isACL(row.document?.value);
    if (row.kind !== "topic-view" || row.reason !== "view") return;
    stats.views++;
    const id = local(row.document?.argument, legacy);
    const arg = id ? read(id) : undefined;
    const value = arg?.value;
    const topic = post(value, "createdBy");
    const title = isFabricPlainObject(value) ? size(value.title) : undefined;
    const list = isFabricPlainObject(value) ? value.comments : undefined;
    excluded(topics, arg, !!topic && !!title && Array.isArray(list));
    if (!Array.isArray(list)) return;
    const replies: PostSize[] = [];
    for (const entry of list) {
      const linked = decodedLinkOf(entry);
      const ref = local(entry, legacy);
      const doc = linked ? (ref ? read(ref) : undefined) : arg;
      if (linked) stats.linked++;
      else stats.inline++;
      const reply = post(linked ? doc?.value : entry, "author");
      excluded(comments, doc, !!reply);
      if (reply) replies.push(reply);
    }
    if (topic && title && (limit === undefined || threads.length < limit)) {
      threads.push({ ...topic, title, comments: replies });
    }
  };
  return { stats, threads, observe };
}
