/** Runs one offline carry list and reports outcomes in dependency order. */

import { isFabricPlainObject } from "@commonfabric/data-model";

import type { CliRowSession } from "../../cli/lib/row/client.ts";
import type { SigningKey } from "../../row-client/src/identity/mod.ts";
import {
  type Records,
  transitionIdentities,
  type TransitionIdentity,
} from "./identity.ts";
import {
  type CarryMap,
  carryMaps,
  encodeArguments,
  project,
  type Reference,
} from "./maps.ts";
import {
  type Declaration,
  guarded,
  type Integrity,
  type Observer,
  readCopies,
  type SourceRow,
} from "./source.ts";
import {
  connect,
  demand,
  destination,
  eventFor,
  type Installation,
  type Server,
  submit,
} from "./target.ts";
import { compareViews, type ViewerResult } from "./verify.ts";

/** Each source file has its own deployment and pattern inventory. */
export interface Space {
  legacy: string;
  space: string;
  catalog: Declaration[];
  installations: Record<string, Installation>;
}

/** The owner supplies the snapshot inventory and fixes the retry time once. */
export interface Inventory extends Records {
  server: string;
  createdAtMs: number;
  spaces: Record<string, Space>;
  addresses?: Record<string, string>;
}

/** Optional observers run after a completed step, including during rehearsal. */
export interface Options extends Inventory, Server {
  source: string;
  carry: readonly string[];
  key: SigningKey;
  maps?: readonly CarryMap[];
  rehearsal?: boolean;
  topicLimit?: number;
  viewers?: readonly SigningKey[];
  onBusy?: (ms: number) => void;
  onDocument?: Observer;
  onPhase?: (phase: "scan" | "commit" | "compare") => void;
  onStep?: (step: "read" | "write" | "verify") => void;
}

/** Itemized evidence retains source coordinates and receipts, never event data. */
export type Item = Omit<SourceRow, "document" | "history"> & {
  status: "carried" | "skipped" | "refused";
  count: number;
  clientEventId?: string;
  targetId?: string;
  instance?: string;
  planHash?: string;
  relation?: number;
  allocations?: string[];
};

/** Totals count excluded history revisions individually. */
interface Counts {
  carried: number;
  skipped: number;
  refused: number;
  unmappedLabels: number;
  incompatible: number;
  reasons: Record<string, number>;
}

/** JSON report suitable for comparing rehearsals and reviewing omissions. */
export interface Report {
  issuer: string;
  rehearsal: boolean;
  carry: readonly string[];
  integrity: Integrity[];
  identities: TransitionIdentity[];
  items: Item[];
  counts: Record<string, Counts>;
  viewers: ViewerResult[];
}

/** Aggregates the same per-item reasons shown in the detailed report. */
function totals(items: Item[], carry: readonly string[]) {
  const counts: Record<string, Counts> = Object.create(null);
  const bucket = (kind: string) =>
    counts[kind] ??= {
      carried: 0,
      skipped: 0,
      refused: 0,
      unmappedLabels: 0,
      incompatible: 0,
      reasons: Object.create(null),
    };
  carry.forEach(bucket);
  for (const item of items) {
    const current = bucket(item.kind);
    current[item.status] += item.count;
    if (item.reason) {
      current.reasons[item.reason] = (current.reasons[item.reason] ?? 0) +
        item.count;
      if (["missing-label", "unmapped-label"].includes(item.reason)) {
        current.unmappedLabels++;
      }
      if (item.reason === "incompatible") current.incompatible++;
    }
  }
  return counts;
}

/** Carries a single snapshot in dependency order on one writer session. */
async function write(
  options: Options,
  session: CliRowSession,
  rows: SourceRow[],
  identities: Map<string, TransitionIdentity>,
) {
  const maps = new Map((options.maps ?? carryMaps).map((m) => [m.kind, m]));
  const destinations = new Map<string, ReturnType<typeof destination>>();
  const known = new Set<string>();
  const topics = new Map<
    string,
    Map<string, Reference & { instance: string }>
  >();
  const items: Item[] = [];
  let selectedTopics = 0;
  rows.sort((a, b) =>
    Number(!!maps.get(a.kind)?.afterTopics) -
    Number(!!maps.get(b.kind)?.afterTopics)
  );
  for (const row of rows) {
    const { document, history, ...address } = row;
    const { file, kind, id } = row;
    if (history) {
      items.push({
        ...address,
        count: history,
        status: "skipped",
        reason: "history",
      });
    }
    const item: Item = { ...address, status: "skipped", count: 1 };
    items.push(item);
    if (item.reason) continue;
    const map = maps.get(kind);
    if (!map || !options.carry.includes(kind)) {
      item.reason = "not-listed";
      continue;
    }
    if (
      kind === "topics" && options.topicLimit !== undefined &&
      selectedTopics++ >= options.topicLimit
    ) {
      item.reason = "limit";
      continue;
    }
    const config = options.spaces[file];
    const installation = config.installations[kind];
    if (!Object.hasOwn(config.installations, kind) || !installation) {
      item.reason = "no-installation";
      continue;
    }
    const key = JSON.stringify([file, kind]);
    let target = destinations.get(key);
    if (!target) {
      target = destination(installation, map);
      destinations.set(key, target);
    }
    if (!target.verb) {
      item.reason = "missing-verb";
      continue;
    }
    const relations = [...target.verb.effects.creates];
    if (
      !relations.length || (relations.length > 1 && !target.site) ||
      (kind === "topics" && relations.length !== 1)
    ) {
      item.reason = "ambiguous-creation";
      continue;
    }
    let args;
    try {
      const value = document?.value;
      if (
        kind === "comments" && isFabricPlainObject(value) &&
        value.removedAt !== undefined
      ) {
        item.reason = "retracted";
        continue;
      }
      const projected = project(map, value, {
        identities,
        addresses: options.addresses ?? {},
        topic: (parent) => {
          const ref = topics.get(file)?.get(parent);
          return ref?.instance === installation.instance ? ref : undefined;
        },
      });
      if (projected.reason) {
        item.reason = projected.reason;
        continue;
      }
      args = encodeArguments(
        map.arguments(projected.fields, projected.topic),
        target.plan,
        target.verb.argumentRowType,
      );
    } catch {
      item.reason = "incompatible";
      continue;
    }
    if (!known.has(key)) {
      await demand(session, config.space, target);
      known.add(key);
    }
    const event = eventFor(
      row,
      config.space,
      target,
      args,
      options.createdAtMs,
    );
    item.clientEventId = event.clientEventId;
    item.instance = target.instance;
    item.planHash = target.planHash;
    const outcome = await submit(session, event, options.onBusy);
    if (outcome.kind !== "committed") {
      item.status = "refused";
      item.reason = "reason" in outcome ? outcome.reason.class : outcome.kind;
      continue;
    }
    const minted = outcome.minted.filter((m) =>
      !target.site || m.site === target.site
    );
    if (minted.length !== 1 || minted[0].id === id) {
      item.reason = "unresolved-commit";
      item.allocations = outcome.minted.map((m) => m.id);
      continue;
    }
    item.status = "carried";
    item.targetId = minted[0].id;
    if (kind === "topics") {
      item.relation = relations[0];
      const byId = topics.get(file) ?? new Map();
      byId.set(id, {
        id: item.targetId,
        relation: item.relation,
        instance: target.instance,
      });
      topics.set(file, byId);
    }
    options.onStep?.("write");
  }
  return items;
}

/** Performs the same ordinary server writes during rehearsal and cutover. */
export async function runTransition(options: Options): Promise<Report> {
  const { result, integrity } = await guarded(options.source, async (paths) => {
    const maps = options.maps ?? carryMaps;
    const kinds = new Set(maps.map((m) => m.kind));
    if (
      !Number.isSafeInteger(options.createdAtMs) || options.createdAtMs < 0 ||
      !options.carry.length || kinds.size !== maps.length ||
      options.viewers?.length === 0 ||
      (options.topicLimit !== undefined &&
        (!options.rehearsal || !Number.isSafeInteger(options.topicLimit) ||
          options.topicLimit < 1)) ||
      options.carry.some((kind) =>
        maps.filter((m) => m.kind === kind && m.label === "public").length !== 1
      )
    ) throw new Error("Invalid carry selection or event time");
    options.onPhase?.("scan");
    const { copies, principals } = readCopies(
      options,
      paths,
      options.onDocument,
    );
    options.onPhase?.("commit");
    options.onStep?.("read");
    const identities = await transitionIdentities(options, principals);
    const session = await connect(options, options.key);
    let items: Item[];
    try {
      items = await write(
        options,
        session,
        [...copies.values()].flatMap((c) => c.rows),
        identities,
      );
    } finally {
      await session.close();
    }
    options.onPhase?.("compare");
    const viewers = options.viewers
      ? await compareViews(options, paths, items, identities)
      : [];
    return {
      issuer: options.key.did,
      rehearsal: !!options.rehearsal,
      carry: options.carry,
      identities: [...identities.values()],
      items,
      counts: totals(items, options.carry),
      viewers,
    };
  });
  return { ...result, integrity };
}

/** Reopens the copies and new sessions without invoking any verbs. */
export async function verifyTransition(options: Options, report: Report) {
  const { result, integrity } = await guarded(options.source, async (paths) => {
    if (report.issuer !== options.key.did) {
      throw new Error("Different transition principal");
    }
    const { principals } = readCopies(options, paths);
    const identities = await transitionIdentities(options, principals, {
      readOnly: true,
    });
    return await compareViews(options, paths, report.items, identities);
  });
  if (
    integrity.length !== report.integrity.length ||
    integrity.some((item, index) =>
      item.file !== report.integrity[index]?.file ||
      item.before !== report.integrity[index]?.after
    )
  ) throw new Error("Different source snapshot");
  return { viewers: result, integrity };
}

/** Provides an operator summary and the coordinates of each decision. */
export function formatReport(report: Report) {
  const lines = [
    (report.rehearsal ? "Rehearsal" : "Transition") + " by " + report.issuer,
    ...report.integrity.map((r) =>
      JSON.stringify(r.file) + " SHA-256 " + r.before + " → " + r.after
    ),
  ];
  for (const [kind, c] of Object.entries(report.counts)) {
    lines.push(
      JSON.stringify(kind) + " — " + c.carried + " carried, " + c.skipped +
        " skipped, " + c.refused + " refused, " + c.unmappedLabels +
        " unmatched labels, " + c.incompatible + " incompatible values",
    );
  }
  for (const item of report.items) {
    const name = JSON.stringify([item.file, item.scope, item.id]);
    lines.push(
      "  " + name + " × " + item.count + " " + item.status + " " +
        (item.reason ?? item.targetId),
    );
  }
  for (const identity of report.identities) {
    lines.push(
      JSON.stringify(identity.legacy) + " → " +
        ("did" in identity ? identity.did : identity.reason),
    );
  }
  for (const viewer of report.viewers) {
    lines.push(
      viewer.viewer + " — " + viewer.matches + " matches, " +
        viewer.differences.length + " differences",
    );
    for (const diff of viewer.differences) {
      lines.push("  " + JSON.stringify(diff));
    }
  }
  return lines.join("\n");
}
