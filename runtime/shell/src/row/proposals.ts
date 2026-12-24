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
import {
  interaction,
  type ReviewEntry,
  reviewList,
} from "@commonfabric/client";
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
  targetBusy,
  type TargetReview,
  targetSession,
  unread,
} from "./proposal-target.ts";

const lineage =
  "51e241fe1c433173f66345bc3cb36b86a3e9ae292d673ada08ac82734337d415";
const subscription = 0x7fff_fff0;

/** How many targets are read at a time, each on a session of its own. */
const readsAtOnce = 4;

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

  /** The approved plan of the target. Absent in a release without the field. */
  readonly plan?: string;

  /** Seconds, or 0 while pending. Absent in a release without the field. */
  readonly decidedAt?: number;
}

/** One proposal on the page. */
interface Card {
  readonly proposal: Proposal;
  readonly item: HTMLElement;

  /** What the card shows about the target. */
  review: TargetReview;

  /** Shows another review, and keeps what the card offers. */
  show(review: TargetReview): void;

  /** Shows another review, and offers what it allows. */
  draw(review: TargetReview, note?: string): void;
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
    const plan = field("plan");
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
      ...(plan?.kind === "text" && { plan: plan.value }),
      ...(decidedAt?.kind === "number" && { decidedAt: decidedAt.value }),
    };
  });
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
  readonly details: readonly ReviewEntry[];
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

/**
 * Keeps the inbox optional for personal spaces created without Home setup.
 * `open` opens a further session of this device, on which targets are read.
 * These sessions end with the connection, or once `drawn` says that the page
 * no longer shows the panel.
 */
export async function proposalsPanel(
  parent: HTMLElement,
  device: DeviceIdentity,
  connection: DeviceConnection,
  open: () => Promise<DeviceConnection>,
  drawn: AbortSignal,
) {
  if (drawn.aborted) return;
  const panel = element("section");
  const { driver } = connection;
  const ending = new AbortController();
  const ended = ending.signal;
  const end = () => ending.abort();
  connection.socket.addEventListener("close", end, { signal: ended });
  drawn.addEventListener("abort", end, { signal: ended });
  let cards = new Map<string, Card>();
  // Cards whose target is still to be read, and those being read now with a
  // function that gives up their place.
  const waiting = new Set<Card>();
  const reading = new Map<Card, () => void>();
  let readers = 0;

  /** Reads the waiting targets one after another on one session. */
  const reader = async () => {
    readers++;
    let session: ReturnType<typeof targetSession> | undefined;
    for (const card of waiting) {
      waiting.delete(card);
      if (!session) {
        session = targetSession(open, ended);
        // The next session opens after this one, so that a session for another
        // part of the page waits for one handshake at most.
        session.opened(read);
      }
      const left = Promise.withResolvers<undefined>();
      reading.set(card, () => left.resolve(undefined));
      const review = await Promise.race([
        session.read(card.proposal),
        left.promise,
      ]);
      reading.delete(card);
      if (review) card.draw(review);
      if (!review || review.retry) {
        // The server ended the session, or still works on the last request.
        session.close();
        session = undefined;
      }
    }
    session?.close();
    readers--;
  };
  const read = () => {
    if (waiting.size && readers < readsAtOnce) reader();
  };

  /** Keeps these cards, and reads no target of another. */
  const keep = (kept: typeof cards) => {
    const remaining = new Set(kept.values());
    for (const card of cards.values()) {
      if (remaining.has(card)) continue;
      waiting.delete(card);
      reading.get(card)?.();
    }
    cards = kept;
  };
  const clear = (...shown: HTMLElement[]) => {
    keep(new Map());
    panel.replaceChildren(...shown);
  };
  const unavailable = () => clear(element("p", "Proposals unavailable"));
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

    /** Finds a decision that the person can make in this release. */
    const decision = (name: keyof typeof labels) => {
      const verb = api.exports.find((v) =>
        v.kind === "verb" && v.name === name
      );
      return verb?.kind === "verb" && verb.needsPerson &&
          verb.callable !== "doesNotMeet"
        ? verb
        : undefined;
    };
    const cancel = decision("cancel");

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

    const decide = async (verb: VerbExport, title: string, card: Card) => {
      const { proposal } = card;
      // The approval holds for the plan that the target has now.
      if (verb.name === "approve") {
        const session = targetSession(open, ended);
        const now = await session.read(proposal);
        session.close();
        if (now.retry) throw new Error(targetBusy);
        if (now.action !== card.review.action) {
          return card.draw(
            now,
            "The target changed. Review the proposal again.",
          );
        }
        // Another title does not change the action, and the person sees it.
        card.show(now);
      }
      const { review } = card;
      const fresh = await current(proposal);
      // The server does not run an event again that has the ID of an earlier one.
      const id = crypto.getRandomValues(new Uint8Array(32)).toHex();
      const event = await proposalEvent(
        device,
        driver,
        verb,
        { instance, planHash: api.planHash },
        {
          title: labels[verb.name as keyof typeof labels] + ": " + title,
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

    /** Draws a proposal, which can be refused before its target is read. */
    const newCard = (proposal: Proposal): Card => {
      const approved = proposal.status === "approved";
      const title = approved
        ? "You approved an action for your agent"
        : "Your agent wants to run an action";
      const item = element("article");
      const about = element("div");
      const later = element("div");
      item.append(element("strong", title), about);
      if (approved) {
        const time = proposal.decidedAt
          ? " " + new Date(proposal.decidedAt * 1000).toLocaleString()
          : "";
        item.append(element("p", "Approved" + time));
      }
      const offer = (parent: HTMLElement, name: keyof typeof labels) => {
        const verb = decision(name);
        const { plan } = card.review;
        if (!verb || !decisionInputs(verb.event, { ...proposal, plan })) return;
        action(parent, labels[name], () => decide(verb, title, card));
      };
      const card: Card = {
        proposal,
        item,
        review: unread(proposal),
        show(review) {
          card.review = review;
          about.replaceChildren(reviewList(review.details));
        },
        draw(review, note) {
          card.show(review);
          later.replaceChildren();
          if (note) later.append(element("p", note));
          if (review.retry) {
            action(later, "Read the target again", () => {
              if (!waiting.has(card) && !reading.has(card)) {
                card.draw(unread(proposal));
                waiting.add(card);
                read();
              }
              return Promise.resolve();
            });
          }
          if (review.plan === undefined) return;
          if (!approved) offer(later, "approve");
          else if (proposal.plan && proposal.plan !== review.plan) {
            later.append(
              element("p", "The target's pattern changed after the approval."),
            );
          }
        },
      };
      card.draw(card.review);
      offer(item, approved ? "cancel" : "reject");
      item.append(later);
      return card;
    };

    const render = (value?: ResultValue) => {
      const all = readProposals(column, value);
      const having = (status: string) => all.filter((p) => p.status === status);
      // An approval can be canceled for as long as it is approved.
      const rows = [
        ...having("pending"),
        ...(cancel ? having("approved") : []),
      ];
      // A card of an unchanged proposal keeps what it read about the target.
      keep(
        new Map(rows.map((row) => {
          const key = JSON.stringify(row);
          const known = cards.get(key);
          const card = known ?? newCard(row);
          if (!known) waiting.add(card);
          return [key, card];
        })),
      );
      panel.replaceChildren(
        ...(rows.length ? [element("h2", "Proposals of your agents")] : []),
        ...[...cards.values()].map((card) => card.item),
      );
      read();
    };
    const apply = (rows: ReturnType<typeof decodeRows>) => {
      if (rows.instance !== instance || rows.view !== view.id || rows.hasMore) {
        return unavailable();
      }
      for (const edit of rows.edits) {
        if (edit.kind === "remove") clear();
        if (edit.kind === "update") {
          render(edit.fields.get(column.id)?.value);
        }
      }
    };
    const first = await driver.subscribe(subscription, undefined, options);
    if (ended.aborted) return;
    if (first.kind !== "first") return unavailable();
    // The rest of Home does not wait until the targets have answered.
    apply(decodeRows(first, subscription, api));
    const release = driver.onFrame((frame) => {
      if (!frame.deltas.some((d) => d.subId === subscription)) return;
      try {
        apply(decodeRows(frame, subscription, api));
      } catch {
        unavailable();
      }
    });
    ended.addEventListener("abort", release);
  } catch {
    unavailable();
  }
}
