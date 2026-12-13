/** Field parity uses fresh inspector reads and independent viewer sessions. */

import { describeFailure } from "@commonfabric/js-values/describe-failure";

import type { ACL } from "@commonfabric/memory/acl";
import type { ResultValue } from "@commonfabric/row-client/protocol";
import { decodedLinkOf, getAtPath } from "@commonfabric/state-inspector";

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
      if (map.personal) continue;
      const group = carried.filter((i) => i.kind === map.kind && !i.recipient);
      for (const item of carried) {
        if (item.kind === map.kind && item.recipient) {
          result.unchecked.push(item.targetId!);
        }
      }
      if (!group.length) continue;
      const target = destination(installations[map.pattern], map);
      let rows: Awaited<ReturnType<typeof readView>> | undefined;
      let failure: string | undefined;
      try {
        rows = await readView(session, space, target);
      } catch (error) {
        const message = describeFailure(error);
        if (
          allowed ||
          !(error instanceof Error &&
            error.message === "Row subscription refused")
        ) failure = message;
      }
      for (const item of group) {
        const { file, id } = item;
        const diff = (field: string, expected: string, actual: string) =>
          result.differences.push({ file, id, field, expected, actual });
        const row = source.get(coordinate(item));
        if (
          !row || row.fingerprint !== item.fingerprint || row.person ||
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
            const principal = identities.get(expected ?? "");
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
    }
    return result;
  } finally {
    await session.close();
  }
}
