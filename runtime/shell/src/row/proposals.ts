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
  type InterfaceExport,
  type InterfaceField,
  type Positions,
  type ResultValue,
  spaceArguments,
  type StructuralType,
} from "@commonfabric/client/protocol";

import { RowUnavailable } from "../../../client/src/driver/mod.ts";
import { action, element } from "./controls.ts";
import { committed, reviewRows } from "./members.ts";
import {
  type ProposalText,
  reviewTarget,
  type TargetReview,
} from "./proposal-target.ts";

const lineage =
  "51e241fe1c433173f66345bc3cb36b86a3e9ae292d673ada08ac82734337d415";
const subscription = 0x7fff_fff0;

/** The server accepts no event that is older than this many seconds. */
const retryWindow = 24 * 60 * 60;

/** The decisions that the panel offers, with the labels of their buttons. */
const labels = {
  approve: "Approve",
  reject: "Reject",
  cancel: "Cancel approval",
} as const;

type VerbExport = Extract<InterfaceExport, { kind: "verb" }>;

interface Proposal extends ProposalText {
  readonly proposalId: string;
  readonly settlement: string;
  readonly status: string;

  /** Seconds, or 0 while pending. Absent in a release without the field. */
  readonly decidedAt?: number;
}

/** Reads each proposal by the names of its fields. */
function readProposals({ type }: InterfaceField, value?: ResultValue) {
  if (
    value?.kind !== "array" || type.kind !== "array" ||
    type.element.kind !== "record"
  ) throw new Error("Incomplete proposal list");
  const numbers = new Map(type.element.fields.map((f) => [f.name, f.id]));
  return value.items.map((item): Proposal => {
    const field = (name: string) => {
      const id = numbers.get(name);
      return item?.kind === "record" && id !== undefined
        ? item.fields.get(id)
        : undefined;
    };
    function text(name: string) {
      const found = field(name);
      if (found?.kind !== "text") throw new Error("Missing proposal field");
      return found.value;
    }
    const decidedAt = field("decidedAt");
    return {
      args: text("args"),
      delegate: text("delegate"),
      proposalId: text("proposalId"),
      settlement: text("settlement"),
      status: text("status"),
      summary: text("summary"),
      target: text("target"),
      verb: text("verb"),
      ...(decidedAt?.kind === "number" && { decidedAt: decidedAt.value }),
    };
  });
}

/** The decisions that a person can still make about a proposal. */
function open({ status, decidedAt }: Proposal): (keyof typeof labels)[] {
  if (status === "pending") return ["approve", "reject"];
  return status === "approved" && decidedAt !== undefined &&
      Date.now() / 1000 - decidedAt < retryWindow
    ? ["cancel"]
    : [];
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

/** What a decision sends, and the text that the person confirms. */
export interface Decision {
  readonly title: string;
  readonly details: string;
  readonly proposalId: string;

  /** Names the decision. A cancellation names the approval that it ends. */
  readonly settlement: string;

  /** The ID of the event, where it is not the settlement. */
  readonly event?: string;

  /** The plan of the target that the person was shown. */
  readonly plan?: string;
}

/**
 * Pairs each argument of a decision with its value, or returns nothing where a
 * release takes other arguments than exactly these texts. Not every decision
 * records the plan.
 */
function decisionInputs(
  event: StructuralType,
  { proposalId, settlement, plan }: Omit<Decision, "title" | "details">,
) {
  if (event.kind !== "record") return;
  const values = new Map(Object.entries({ proposalId, settlement, plan }));
  const inputs: { id: number; name: string; value: string }[] = [];
  for (const { id, name, type } of event.fields) {
    const value = values.get(name);
    if (
      value === undefined || type.kind !== "scalar" || type.name !== "string"
    ) return;
    values.delete(name);
    inputs.push({ id, name, value });
  }
  values.delete("plan");
  return values.size ? undefined : inputs;
}

/** Binds the Home decision to the verb and delivery the person reviewed. */
export async function proposalEvent(
  device: DeviceIdentity,
  driver: DeviceConnection["driver"],
  verb: { id: number; name: string; event: StructuralType },
  { instance, planHash }: { instance: string; planHash: string },
  decision: Decision,
  fresh: { seq: bigint; subId: number; positions: Positions },
  view: number,
) {
  const { title, details, settlement, event } = decision;
  const inputs = decisionInputs(verb.event, decision);
  if (!inputs) throw new Error("Unknown decision");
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
      inputs: inputs.map(({ name }) => name),
      nonce: crypto.getRandomValues(new Uint8Array(32)).toHex(),
      decision: {
        title,
        details,
        values: Object.fromEntries(
          inputs.map(({ name, value }) => [name, value]),
        ),
      },
    })
  );
  const args = spaceArguments(
    new Map<number, ResultValue>(
      inputs.map(({ id, value }) => [id, { kind: "text", value }]),
    ),
  );
  const evidence = interaction.templateEvidence(
    { seq: fresh.seq, bindings: [] },
    { subId: fresh.subId, view },
    fresh.positions,
    proof.payload,
  );
  return driver.event(verb.id, args, event ?? settlement, {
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
  let renders = 0;
  let latest: ResultValue | undefined;
  const unavailable = () => {
    renders++;
    panel.replaceChildren(element("p", "Proposals unavailable"));
  };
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

    /** Finds the row as the server has it now, or fails if it differs. */
    const current = async (proposal: Proposal) => {
      const sub = subscription + 1;
      const fresh = await driver.subscribe(sub, undefined, {
        ...options,
        once: true,
      });
      if (
        fresh.kind !== "first" ||
        !Number.isSafeInteger(Number(fresh.positions.space))
      ) throw new Error("Review unavailable");
      const rows = decodeRows(fresh, sub, api);
      const edit = rows.edits.find((e) => e.kind === "update");
      if (
        rows.instance !== instance || rows.view !== view!.id ||
        !readProposals(column, edit?.fields.get(column.id)?.value).some((row) =>
          JSON.stringify(row) === JSON.stringify(proposal)
        )
      ) throw new Error("Proposal changed");
      return fresh;
    };

    const decide = async (
      verb: VerbExport,
      proposal: Proposal,
      review: TargetReview,
    ) => {
      // The approval holds for the plan that the target has now.
      if (verb.name === "approve") {
        const { details, plan } = await reviewTarget(connection, proposal);
        if (details !== review.details || plan !== review.plan) {
          await render(latest);
          panel.append(
            element("p", "The target changed. Review the proposal again."),
          );
          return;
        }
      }
      const fresh = await current(proposal);
      // The server does not run an event again that has the ID of an earlier one.
      const id = crypto.getRandomValues(new Uint8Array(32)).toHex();
      const event = await proposalEvent(
        device,
        driver,
        verb,
        { instance, planHash: api.planHash },
        {
          title: labels[verb.name as keyof typeof labels] + ": " +
            review.title,
          details: review.details,
          proposalId: proposal.proposalId,
          settlement: verb.name === "cancel" ? proposal.settlement : id,
          event: id,
          plan: review.plan,
        },
        fresh,
        view!.id,
      );
      committed(await driver.invoke(event));
    };

    const card = (proposal: Proposal, review: TargetReview) => {
      const item = element("article");
      const details = element("pre", review.details);
      details.style.whiteSpace = "pre-wrap";
      item.append(element("strong", review.title), details);
      if (proposal.status === "approved") {
        const time = new Date(proposal.decidedAt! * 1000).toLocaleString();
        item.append(element("p", "Approved " + time));
      }
      for (const name of open(proposal)) {
        const verb = api.exports.find((v) =>
          v.kind === "verb" && v.name === name
        );
        if (
          verb?.kind !== "verb" || !verb.needsPerson ||
          verb.callable === "doesNotMeet" ||
          name === "approve" && review.plan === undefined ||
          !decisionInputs(verb.event, { ...proposal, plan: review.plan })
        ) continue;
        action(item, labels[name], () => decide(verb, proposal, review));
      }
      return item;
    };

    const render = async (value?: ResultValue) => {
      latest = value;
      const turn = ++renders;
      const rows = readProposals(column, value).filter((row) =>
        open(row).length
      );
      const cards = await Promise.all(
        rows.map(async (row) => card(row, await reviewTarget(connection, row))),
      );
      // A later delivery replaces what this one read about the targets.
      if (turn !== renders) return;
      panel.replaceChildren(
        ...(cards.length
          ? [element("h2", "Proposals of your agents"), ...cards]
          : []),
      );
    };
    const apply = async (rows: ReturnType<typeof decodeRows>) => {
      if (rows.instance !== instance || rows.view !== view.id || rows.hasMore) {
        return unavailable();
      }
      for (const edit of rows.edits) {
        if (edit.kind === "remove") {
          renders++;
          panel.replaceChildren();
        }
        if (edit.kind === "update") {
          await render(edit.fields.get(column.id)?.value);
        }
      }
    };
    const first = await driver.subscribe(subscription, undefined, options);
    if (first.kind !== "first") return unavailable();
    // The rest of Home does not wait until every target has answered.
    const show = async (...frame: Parameters<typeof decodeRows>) =>
      await apply(decodeRows(...frame));
    show(first, subscription, api).catch(unavailable);
    const release = driver.onFrame((frame) => {
      if (!frame.deltas.some((d) => d.subId === subscription)) return;
      show(frame, subscription, api).catch(unavailable);
    });
    connection.socket.addEventListener("close", release, { once: true });
  } catch {
    unavailable();
  }
}
