/** Field parity uses fresh inspector reads and independent viewer sessions. */

import { describeFailure } from "@commonfabric/js-values/describe-failure";
import { parseAddressStrict } from "@commonfabric/row-client/address";
import type { ResultValue } from "@commonfabric/row-client/protocol";
import { decodedLinkOf, getAtPath } from "@commonfabric/state-inspector";

import type { CliRowSession } from "../../cli/lib/row/client.ts";
import type { TransitionIdentity } from "./identity.ts";
import { carryMaps } from "./maps.ts";
import { connect, destination, readView } from "./target.ts";
import { readCopies } from "./source.ts";
import type { Item, Options } from "./transition.ts";

/** An unavailable view is a discrepancy even if another viewer could read it. */
export interface ViewerResult {
  viewer: string;
  matches: number;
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

/** Compares each carried source path with its declared column, including absence. */
export async function compareViews(
  options: Options,
  paths: string[],
  items: Item[],
  identities: Map<string, TransitionIdentity>,
) {
  if (!options.viewers?.length) {
    throw new Error("Verification requires viewers");
  }
  const { copies } = readCopies(options, paths);
  const maps = options.maps ?? carryMaps;
  const carried = items.filter((i) => i.status === "carried");
  if (
    carried.some((item) =>
      !copies.has(item.file) ||
      maps.filter((m) => m.kind === item.kind).length !== 1
    )
  ) throw new Error("Incomplete verification inventory");
  const results: ViewerResult[] = [];
  for (const key of options.viewers) {
    const viewer = key.did;
    const result: ViewerResult = { viewer, matches: 0, differences: [] };
    results.push(result);
    let session: CliRowSession | undefined;
    let denied = false;
    try {
      session = await connect(options, key);
    } catch (error) {
      if (!(error instanceof Error && error.message === "authentication")) {
        throw error;
      }
      denied = true;
    }
    try {
      for (const [file, copy] of copies) {
        const config = options.spaces[file];
        const source = new Map(
          copy.rows.filter((row) => row.scope === "space").map(
            (row) => [row.id, row],
          ),
        );
        const topics = new Map(
          carried.filter((i) => i.file === file && i.kind === "topics").map(
            (i) => [i.id, i.targetId],
          ),
        );
        const allowed = copy.acl && Object.keys(copy.acl).some((id) => {
          const principal = identities.get(id);
          return id === "*" ||
            (principal && "did" in principal && principal.did === viewer);
        });
        for (const map of maps) {
          const group = carried.filter((i) =>
            i.file === file && i.kind === map.kind
          );
          if (!group.length) continue;
          const target = destination(config.installations[map.kind], map);
          let rows: Awaited<ReturnType<typeof readView>> | undefined;
          let failure: string | undefined;
          if (session) {
            try {
              rows = await readView(session, config.space, target);
            } catch (error) {
              failure = describeFailure(error);
            }
          }
          options.onStep?.("verify");
          for (const item of group) {
            const { id } = item;
            const diff = (field: string, expected: string, actual: string) =>
              result.differences.push({ file, id, field, expected, actual });
            const row = source.get(id);
            if (
              !row || row.reason || row.kind !== map.kind ||
              row.fingerprint !== item.fingerprint || !copy.acl
            ) {
              diff(
                "source",
                "readable source and ACL",
                row?.reason ?? "unavailable",
              );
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
              diff("visibility", "visible", denied ? "denied" : "missing");
              continue;
            }
            for (const [field, spec] of Object.entries(map.fields)) {
              const { path, column, type, continuationColumn } = spec;
              const value = getAtPath(row.document?.value, path);
              let expected = typeof value === "string" ? value : undefined;
              if (type === "topic") {
                expected = topics.get(
                  expected ?? decodedLinkOf(value)?.id ?? "",
                );
              }
              if (type === "principal") {
                const principal = identities.get(expected ?? "");
                expected = principal && "did" in principal
                  ? principal.did
                  : undefined;
              }
              if (type === "address" || type === "space") {
                const address = options.addresses?.[expected ?? ""];
                expected = type === "space" && address
                  ? parseAddressStrict(address).space ?? undefined
                  : address;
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
              if (issuer === options.key.did) result.matches++;
              else diff("issuer", options.key.did, issuer ?? "missing");
            }
          }
        }
      }
    } finally {
      await session?.close();
    }
  }
  return results;
}
