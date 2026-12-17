/** Field parity uses fresh inspector reads and independent viewer sessions. */

import { describeFailure } from "@commonfabric/js-values/describe-failure";

import type { ACL } from "@commonfabric/memory/acl";
import type { ResultValue } from "@commonfabric/row-client/protocol";
import { decodedLinkOf, getAtPath } from "@commonfabric/state-inspector";

import { RowUnavailable } from "../../row-client/src/driver/mod.ts";
import type { SigningKey } from "../../row-client/src/identity/mod.ts";
import type { Member } from "./directory.ts";
import type { TransitionIdentity } from "./identity.ts";
import { carryMaps } from "./maps.ts";
import {
  connect,
  destination,
  type Installation,
  readView,
  type Server,
} from "./target.ts";
import type { SourceRow } from "./source.ts";
import type { Item } from "./transition.ts";

/** An unavailable view is a discrepancy even if another viewer could read it. */
export interface ViewerResult {
  viewer: string;
  matches: number;
  role: Member["role"] | "outsider";
  represents?: string;

  /** Carried personal notes whose name and text this viewer cannot read. */
  unchecked: string[];

  differences: {
    file: string;
    id: string;
    field: string;
    expected: string;
    actual: string;
  }[];
}

/** Retains the distinction between text, row references and principal bytes. */
function actualValue(value: ResultValue | undefined, type?: string) {
  if (!value) return;
  if (type === "topic") return value.kind === "ref" ? value.value : undefined;
  if (type === "principal" && value.kind === "opaque") {
    return new TextDecoder("utf-8", { fatal: true }).decode(value.value);
  }
  return value.kind === "text" ? value.value : undefined;
}

/** A missing array or a non-text part makes the whole projection incompatible. */
function continuedText(
  first: string | undefined,
  tail: ResultValue | undefined,
) {
  if (first === undefined || tail?.kind !== "array") return;
  const parts = [first];
  for (const item of tail.items) {
    if (item?.kind !== "text") return;
    parts.push(item.value);
  }
  return parts.join("");
}

/** The filtered notes array omits row IDs and permits identical messages. */
function visibleNotes(rows: Awaited<ReturnType<typeof readView>>) {
  const counts = new Map<string, number>();
  const [row] = rows.values();
  if (rows.size !== 1 || row.size !== 1) return;
  const [list] = row.values();
  if (list.kind !== "array") return;
  for (const item of list.items) {
    if (item?.kind !== "record" || item.fields.size !== 2) return;
    const name = actualValue(item.fields.get(0));
    const text = actualValue(item.fields.get(1));
    if (name === undefined || text === undefined) return;
    const key = JSON.stringify([name, text]);
    counts.set(key, (counts.get(key) ?? 0) + 1);
  }
  return counts;
}

/** Reads a fresh projection as a temporary principal with one member's role. */
export async function compareViews(
  server: Server,
  space: string,
  items: Item[],
  sourceRows: SourceRow[],
  identities: Map<string, TransitionIdentity>,
  installations: Record<string, Installation>,
  issuerDid: string,
  key: SigningKey,
  member?: Member,
  acl?: ACL,
) {
  const result: ViewerResult = {
    viewer: key.did,
    role: member?.role ?? "outsider",
    represents: member?.did,
    matches: 0,
    differences: [],
    unchecked: [],
  };
  const session = await connect(server, key);
  const allowed = !!acl?.["*"] ||
    !!member && Object.entries(acl ?? {}).some(([legacy, role]) => {
        const person = identities.get(legacy);
        return person && "did" in person && person.did === member.did &&
          role === member.role;
      });
  const carried = items.filter((item) => item.status === "carried");
  const topics = new Map(
    carried.filter((i) => i.kind === "topics").map((i) => [i.id, i.targetId]),
  );
  const coordinate = (r: Pick<SourceRow, "id" | "scope" | "kind" | "index">) =>
    JSON.stringify([r.scope, r.kind, r.id, r.index]);
  const source = new Map(
    sourceRows.filter((r) => !r.reason).map((r) => [coordinate(r), r]),
  );
  try {
    for (const map of carryMaps) {
      const group = carried.filter((i) =>
        i.kind === map.kind && !!i.person === !!map.personal
      );
      if (!group.length) continue;
      const target = destination(installations[map.pattern], map);
      let rows: Awaited<ReturnType<typeof readView>> | undefined;
      let failure: string | undefined;
      try {
        rows = await readView(session, space, target);
      } catch (error) {
        if (allowed || !(error instanceof RowUnavailable)) {
          failure = describeFailure(error);
        }
      }
      const notes = map.personal && rows ? visibleNotes(rows) : undefined;
      if (map.personal && rows && !notes) failure = "invalid notes projection";
      for (const item of group) {
        const { file, id } = item;
        const diff = (field: string, expected: string, actual: string) =>
          result.differences.push({ file, id, field, expected, actual });
        const row = source.get(coordinate(item));
        if (
          !row || row.fingerprint !== item.fingerprint ||
          row.person !== item.person ||
          row.label !== item.label || row.parent !== item.parent
        ) {
          diff("source", "matching document", "unavailable");
          continue;
        }
        if (
          target.planHash !== item.planHash ||
          target.instance !== item.instance || !item.targetId || failure
        ) {
          diff(
            "view",
            "matching installation",
            failure ?? "different installation",
          );
          continue;
        }
        if (map.personal) {
          const recipient = row.person && identities.get(row.person);
          if (
            !recipient || !("did" in recipient) ||
            recipient.did !== item.recipient
          ) {
            diff("recipient", "matching identity", "unavailable");
            continue;
          }
          // A temporary role cannot stand in for the recipient's identity.
          if (!allowed || recipient.did !== key.did) {
            result.unchecked.push(id);
            continue;
          }
          const name = getAtPath(row.document?.value, map.fields.name.path);
          const text = getAtPath(row.document?.value, map.fields.text.path);
          const pair = JSON.stringify([name, text]);
          const count = notes?.get(pair);
          if (!notes || !count) {
            diff("note", "matching name and text", "missing");
          } else {
            if (count === 1) notes.delete(pair);
            else notes.set(pair, count - 1);
            result.matches++;
          }
          continue;
        }
        const projected = rows?.get(item.targetId);
        if (!allowed) {
          if (projected) diff("visibility", "hidden", "visible");
          else result.matches++;
          continue;
        }
        if (!projected) {
          diff("visibility", "visible", "missing");
          continue;
        }
        for (const [field, spec] of Object.entries(map.fields)) {
          const { path, column, type, continuationColumn } = spec;
          const value = getAtPath(row.document?.value, path);
          let expected = typeof value === "string" ? value : undefined;
          if (field === "author" && value === undefined) {
            const alias = getAtPath(row.document?.value, [path[0] + "Name"]);
            if (typeof alias === "string") expected = alias;
          }
          if (type === "topic") {
            expected = topics.get(
              row.parent ?? expected ?? decodedLinkOf(value)?.id ?? "",
            );
          }
          if (type === "principal") {
            const principal = identities.get(expected ?? row.person ?? "");
            expected = principal && "did" in principal
              ? principal.did
              : undefined;
          }
          const first = actualValue(projected.get(column), type);
          const actual = continuationColumn === undefined
            ? first
            : continuedText(first, projected.get(continuationColumn));
          if (expected !== undefined && expected === actual) {
            result.matches++;
          } else {
            diff(
              field,
              expected ?? "unavailable",
              actual ?? "missing or incompatible",
            );
          }
        }
        if (map.issuerColumn !== undefined) {
          const issuer = actualValue(
            projected.get(map.issuerColumn),
            "principal",
          );
          if (issuer === issuerDid) result.matches++;
          else diff("issuer", issuerDid, issuer ?? "missing");
        }
      }
      if (notes?.size) {
        result.differences.push({
          file: group[0].file,
          id: map.view,
          field: "visibility",
          expected: "only matching notes",
          actual: "unexpected notes",
        });
      }
    }
    return result;
  } finally {
    await session.close();
  }
}
