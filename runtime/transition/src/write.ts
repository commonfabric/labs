/** Commits ordinary application verbs in dependency order. */

import { isFabricPlainObject } from "@commonfabric/data-model";

import type { CliRowSession } from "../../cli/lib/row/client.ts";
import type { TransitionIdentity } from "./identity.ts";
import {
  type Argument,
  type CarryMap,
  carryMaps,
  encodeArguments,
  project,
  type Reference,
} from "./maps.ts";
import type { SourceRow } from "./source.ts";
import { destination, eventFor, type Installation, submit } from "./target.ts";
import type { Item, Options } from "./transition.ts";

type Pending = { item: Item; args: readonly Argument[] };

/** Resolves parents exclusively from the server's allocation receipts. */
export async function write(
  options: Options,
  session: CliRowSession,
  rows: SourceRow[],
  identities: Map<string, TransitionIdentity>,
  space: string,
  installations: Record<string, Installation>,
  skip?: string,
) {
  const topics = new Map<string, Reference>();
  const items: Item[] = [];
  const groups = new Map<CarryMap, Pending[]>();
  const values = new Map<Item, SourceRow["document"]>();
  const now = Date.now();
  for (const row of rows) {
    const { document, history, ...address } = row;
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
    if (skip) {
      item.reason = skip;
      continue;
    }
    if (!options.carry.includes(row.kind)) {
      item.reason = "not-listed";
      continue;
    }
    const map = carryMaps.find((m) =>
      m.kind === row.kind && !!m.personal === !!row.person
    );
    if (!map) {
      item.reason = row.person ? "unmapped-label" : "missing-carry-map";
      continue;
    }
    const list = groups.get(map) ?? [];
    values.set(item, document);
    list.push({ item, args: [] });
    groups.set(map, list);
  }
  for (const map of carryMaps) {
    const group = groups.get(map);
    if (!group) continue;
    // Physical document order says nothing about the order of replies.
    if (map.kind === "comments") {
      group.sort(({ item: a }, { item: b }) => {
        const left = a.parent ?? "";
        const right = b.parent ?? "";
        return left < right
          ? -1
          : left > right
          ? 1
          : (a.index ?? 0) - (b.index ?? 0);
      });
    }
    const target = destination(installations[map.pattern], map);
    const verb = target.verb;
    if (!verb || verb.effects.creates.size !== 1) {
      throw new Error("Expected a single creation relation");
    }
    const [relation] = verb.effects.creates;
    const pending: Pending[] = [];
    for (const entry of group) {
      const { item } = entry;
      const value = values.get(item)?.value;
      if (
        map.kind === "comments" && isFabricPlainObject(value) &&
        value.removedAt !== undefined
      ) {
        item.reason = "retracted";
        continue;
      }
      try {
        const p = project(
          map,
          value,
          {
            identities,
            topic: (id) => topics.get(id),
          },
          item.parent,
          item.person,
        );
        if (p.reason) {
          item.reason = p.reason;
          continue;
        }
        if (map.personal) item.recipient = p.fields.recipient;
        entry.args = map.arguments(p.fields, p.topic);
        pending.push(entry);
      } catch {
        item.reason = "incompatible";
      }
    }
    const bulk = map.pattern === "topics";
    const send = async (batch: Pending[]): Promise<void> => {
      const first = batch[0].item;
      const split = async () => {
        const mid = Math.floor(batch.length / 2);
        await send(batch.slice(0, mid));
        await send(batch.slice(mid));
      };
      let args;
      try {
        const input = bulk
          ? [batch.flatMap((entry) => {
            const list = entry.args[0];
            if (!Array.isArray(list)) {
              throw new TypeError("Expected a row list");
            }
            return list;
          })]
          : batch[0].args;
        args = encodeArguments(input, target.plan, verb!.argumentRowType);
      } catch {
        if (batch.length > 1) return await split();
        first.reason = "incompatible";
        return;
      }
      // Leave room for the stored rows and the signed admission record.
      if (batch.length > 1 && args.length > 48 * 1024) return await split();
      const event = eventFor(
        { ...first, history: 0 },
        space,
        target,
        args,
        now,
      );
      const outcome = await submit(session, event, options.onBusy);
      if (outcome.kind !== "committed") {
        if (
          batch.length > 1 && "reason" in outcome &&
          ["handler", "budget", "invalid"].includes(outcome.reason.class)
        ) return await split();
        for (const { item } of batch) {
          item.clientEventId = event.clientEventId;
          item.status = "refused";
          item.reason = "reason" in outcome
            ? outcome.reason.class
            : outcome.kind;
        }
        return;
      }
      const minted = [...outcome.minted].sort((a, b) =>
        Number(a.ordinal - b.ordinal)
      );
      if (
        minted.length !== batch.length ||
        minted.some((m, i) =>
          m.ordinal !== BigInt(i) || m.site !== minted[0].site ||
          m.id === batch[i].item.id
        )
      ) throw new Error("Ambiguous creation receipt");
      for (const [i, { item }] of batch.entries()) {
        item.clientEventId = event.clientEventId;
        item.targetId = minted[i].id;
        item.instance = target.instance;
        item.planHash = target.planHash;
        item.status = "carried";
        if (map.kind === "topics") {
          topics.set(item.id, { id: item.targetId, relation });
        }
        options.onStep?.("write");
      }
    };
    const size = bulk ? 64 : 1;
    for (let i = 0; i < pending.length; i += size) {
      await send(pending.slice(i, i + size));
    }
  }
  return items;
}
