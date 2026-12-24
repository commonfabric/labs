/**
 * Home's reviewed decisions. The lineage says which pattern an instance runs.
 * The server says whether it supplies the plan, and the evidence names the
 * plan that the person was shown. A release numbers its fields in the order of
 * their names, so the numbers come from the instance's description.
 */

import type {
  DeviceConnection,
  DeviceIdentity,
} from "@commonfabric/lib-shell/row";
import { interaction } from "@commonfabric/client";
import {
  decodeRows,
  type InterfaceField,
  type Positions,
  type ResultValue,
  spaceArguments,
  type StructuralType,
} from "@commonfabric/client/protocol";

import { RowUnavailable } from "../../../client/src/driver/mod.ts";
import { action, element } from "./controls.ts";
import { committed, reviewRows } from "./members.ts";

const lineage =
  "51e241fe1c433173f66345bc3cb36b86a3e9ae292d673ada08ac82734337d415";
const subscription = 0x7fff_fff0;

/** Reads each pending proposal by the names of its fields. */
function pending({ type }: InterfaceField, value?: ResultValue) {
  if (
    value?.kind !== "array" || type.kind !== "array" ||
    type.element.kind !== "record"
  ) throw new Error("Incomplete proposal list");
  const numbers = new Map(type.element.fields.map((f) => [f.name, f.id]));
  return value.items.map((item) => {
    function text(name: string) {
      const id = numbers.get(name);
      const field = item?.kind === "record" && id !== undefined &&
        item.fields.get(id);
      if (!field || field.kind !== "text") {
        throw new Error("Missing proposal field");
      }
      return field.value;
    }
    return {
      args: text("args"),
      delegate: text("delegate"),
      proposalId: text("proposalId"),
      status: text("status"),
      summary: text("summary"),
      target: text("target"),
      verb: text("verb"),
    };
  }).filter((row) => row.status === "pending");
}

/** Prefers the instance whose plan the server supplies. */
async function inbox({ driver }: DeviceConnection) {
  const space = await driver.spaceInstance();
  const list = await driver.describe(space);
  let found;
  for await (const edit of reviewRows(driver, list, space, 9)) {
    const source = edit.fields.get(2)?.value;
    const id = edit.fields.get(1)?.value;
    if (
      source?.kind !== "bytes" || source.value.toHex() !== lineage ||
      id?.kind !== "bytes"
    ) continue;
    const instance = id.value.toHex();
    try {
      found = { instance, api: await driver.describe(instance) };
    } catch (error) {
      // An instance can be removed after it was listed.
      if (!(error instanceof RowUnavailable)) throw error;
      continue;
    }
    if (found.api.system) break;
  }
  return found;
}

/**
 * Pairs the number of each argument of a decision with its value, or returns
 * nothing where a release takes other arguments than exactly these texts.
 */
function decisionArguments(
  event: StructuralType,
  known: { proposalId: string; settlement: string },
) {
  if (event.kind !== "record") return;
  const values = new Map(Object.entries(known));
  const args = new Map<number, ResultValue>();
  for (const { id, name, type } of event.fields) {
    const value = values.get(name);
    if (
      value === undefined || type.kind !== "scalar" || type.name !== "string"
    ) return;
    values.delete(name);
    args.set(id, { kind: "text", value });
  }
  return values.size ? undefined : args;
}

/** Binds the Home decision to the verb and delivery the person reviewed. */
export async function proposalEvent(
  device: DeviceIdentity,
  driver: DeviceConnection["driver"],
  verb: { id: number; name: string; event: StructuralType },
  { instance, planHash }: { instance: string; planHash: string },
  proposal: ReturnType<typeof pending>[number],
  settlement: string,
  fresh: { seq: bigint; subId: number; positions: Positions },
  view: number,
) {
  const { proposalId } = proposal;
  const numbered = decisionArguments(verb.event, { proposalId, settlement });
  if (!numbered) throw new Error("Unknown decision");
  const proof = await device.reviewPattern(() =>
    Promise.resolve({
      plan_hash: planHash,
      template_hash: planHash,
      action_node: String(verb.id),
      instance,
      owning_row: instance,
      positions: {
        space: Number(fresh.positions.space),
        ...(fresh.positions.user !== undefined &&
          { user: Number(fresh.positions.user) }),
      },
      disclosed_bindings: {},
      inputs: ["proposalId", "settlement"],
      nonce: crypto.getRandomValues(new Uint8Array(32)).toHex(),
      decision: {
        title: verb.name + " proposal",
        values: { proposalId, settlement },
        proposal,
      },
    })
  );
  const args = spaceArguments(numbered);
  const evidence = interaction.templateEvidence(
    { seq: fresh.seq, bindings: [] },
    { subId: fresh.subId, view },
    fresh.positions,
    proof.payload,
  );
  return driver.event(verb.id, args, settlement, {
    instance,
    planHash,
    evidence,
  });
}

/** Keeps the inbox optional for personal spaces created without Home setup. */
export async function proposalsPanel(
  parent: HTMLElement,
  device: DeviceIdentity,
  connection: DeviceConnection,
) {
  const panel = element("section");
  const { driver } = connection;
  const unavailable = () =>
    panel.replaceChildren(element("p", "Proposals unavailable"));
  parent.append(panel);
  try {
    const found = await inbox(connection);
    if (!found) return;
    const { instance, api } = found;
    const view = api.exports.find((e) =>
      e.kind !== "verb" && e.name === "proposals"
    );
    if (
      !api.system || !view || view.kind === "verb" ||
      view.rows.kind !== "record"
    ) {
      return unavailable();
    }
    const column = view.rows.fields[0];
    const options = { instance, view: view.id };
    const render = (value?: ResultValue) => {
      const rows = pending(column, value);
      panel.replaceChildren();
      if (rows.length) panel.append(element("h2", "Pending proposals"));
      for (const proposal of rows) {
        const item = element("article");
        const details = element("pre", JSON.stringify(proposal, null, 2));
        details.style.whiteSpace = "pre-wrap";
        item.append(element("strong", proposal.summary), details);
        for (const name of ["approve", "reject", "expire"]) {
          const verb = api.exports.find((v) =>
            v.kind === "verb" && v.name === name
          );
          if (
            verb?.kind !== "verb" || !verb.needsPerson ||
            verb.callable === "doesNotMeet" ||
            !decisionArguments(verb.event, {
              proposalId: proposal.proposalId,
              settlement: "",
            })
          ) continue;
          action(item, name[0].toUpperCase() + name.slice(1), async () => {
            const settlement = crypto.getRandomValues(new Uint8Array(32))
              .toHex();
            const sub = subscription + 1;
            const fresh = await driver.subscribe(sub, undefined, {
              ...options,
              once: true,
            });
            if (
              fresh.kind !== "first" ||
              !Number.isSafeInteger(Number(fresh.positions.space))
            ) throw new Error("Review unavailable");
            const current = decodeRows(fresh, sub, api);
            const edit = current.edits.find((e) => e.kind === "update");
            if (
              current.instance !== instance || current.view !== view.id ||
              !pending(column, edit?.fields.get(column.id)?.value).some((row) =>
                JSON.stringify(row) === JSON.stringify(proposal)
              )
            ) throw new Error("Proposal changed");
            const event = await proposalEvent(
              device,
              driver,
              verb,
              { instance, planHash: api.planHash },
              proposal,
              settlement,
              fresh,
              view.id,
            );
            committed(await driver.invoke(event));
          });
        }
        panel.append(item);
      }
    };
    const apply = (rows: ReturnType<typeof decodeRows>) => {
      if (rows.instance !== instance || rows.view !== view.id || rows.hasMore) {
        return unavailable();
      }
      for (const edit of rows.edits) {
        if (edit.kind === "remove") panel.replaceChildren();
        if (edit.kind === "update") render(edit.fields.get(column.id)?.value);
      }
    };
    const first = await driver.subscribe(subscription, undefined, options);
    if (first.kind !== "first") return unavailable();
    apply(decodeRows(first, subscription, api));
    const release = driver.onFrame((frame) => {
      if (!frame.deltas.some((d) => d.subId === subscription)) return;
      try {
        apply(decodeRows(frame, subscription, api));
      } catch {
        unavailable();
      }
    });
    connection.socket.addEventListener("close", release, { once: true });
  } catch {
    unavailable();
  }
}
