/**
 * What the server says about the action that a proposal names. An agent wrote
 * the proposal, so its address, verb and arguments are shown only as the
 * target's own description has them.
 */

import {
  formatAddress,
  parseAddressLenient,
} from "@commonfabric/client/address";
import type { ReviewEntry } from "@commonfabric/client";
import type { InterfaceField } from "@commonfabric/client/protocol";
import {
  describeSettled,
  type DeviceConnection,
  resolveSettled,
  RowDisconnected,
} from "@commonfabric/lib-shell/row";

import {
  DirectoryBusy,
  RowUnavailable,
} from "../../../client/src/driver/mod.ts";
import { instanceTitle, rootTitle } from "./membership.ts";

/** The text of a proposal, as its agent wrote it. */
export interface ProposalText {
  readonly args: string;
  readonly delegate: string;
  readonly summary: string;
  readonly target: string;
  readonly verb: string;
}

/** What the person is shown about a proposal before they decide. */
export interface TargetReview {
  readonly details: readonly ReviewEntry[];

  /**
   * The plan of the target that has the shown action. Absent where the action
   * cannot be approved, and `details` then says why.
   */
  readonly plan?: string;

  /** Identifies the action and all its details except the released titles. */
  readonly action?: string;

  /** Reading the target again can give another answer. */
  readonly retry?: true;
}

/** What `describeTarget()` found, before the agent's own text is added. */
type Found = Pick<TargetReview, "details" | "plan" | "action">;

/** Says why a target cannot be read now. */
export const targetBusy = "The target cannot be read now.";

/**
 * Characters that leave no mark or could make one text look like another:
 * controls, line separators, marks of the text direction, fillers, every space
 * except the ordinary one, and an ordinary space after another.
 */
const hidden =
  /[\p{Cc}\p{Cf}\p{Zl}\p{Zp}\p{Default_Ignorable_Code_Point}\u2800]|(?! )\p{Zs}|(?<= ) /gu;

/** Writes any value on one line, with hidden characters as escapes. */
function shown(value: unknown) {
  return JSON.stringify(value).replace(
    hidden,
    (c) => "\\u{" + c.codePointAt(0)!.toString(16) + "}",
  );
}

/** The parts of `JSON` that TypeScript's library does not declare. */
const json = JSON as unknown as {
  parse(
    text: string,
    read: (key: string, value: unknown, token: { source: string }) => unknown,
  ): unknown;
  rawJSON?(text: string): unknown;
};

/** Tells whether this browser gives the text of a number that it parses. */
function readsNumbers() {
  let text: string | undefined;
  json.parse("0", (_, __, token?) => text = token?.source);
  return text === "0" && json.rawJSON !== undefined;
}

/**
 * Writes each proposed argument, and each optional one that is missing, or
 * returns nothing where the action does not take these arguments. A number is
 * shown as it is stored, because a parsed one can differ.
 */
function argumentLines(fields: readonly InterfaceField[], text: string) {
  let args: unknown;
  try {
    args = json.parse(
      text,
      (_, value, { source }) =>
        typeof value === "number" ? json.rawJSON!(source) : value,
    );
  } catch {
    return;
  }
  if (typeof args !== "object" || args === null || Array.isArray(args)) return;
  const given = new Map(Object.entries(args));
  const missing = fields.filter((field) => !given.has(field.name));
  if (
    fields.length - missing.length !== given.size ||
    missing.some((field) => !field.optional)
  ) return;
  return fields.map(({ name }) =>
    shown(name) + (given.has(name) ? ": " + shown(given.get(name)) : " not set")
  );
}

/** Reads a title, or nothing where none is released to this person. */
async function quoted(title: () => Promise<string | undefined>) {
  try {
    const text = await title();
    return text?.trim() ? [shown(text)] : [];
  } catch (error) {
    if (error instanceof DirectoryBusy || error instanceof RowDisconnected) {
      throw error;
    }
    return [];
  }
}

/** Reads the target's description, or says why the action cannot be shown. */
async function describeTarget(
  { driver }: DeviceConnection,
  { args, target, verb: name }: ProposalText,
): Promise<Found | string> {
  if (!readsNumbers()) {
    return "This browser cannot show the proposed values exactly. Update it to approve the action.";
  }
  let address;
  try {
    address = parseAddressLenient(target);
  } catch {
    return "The target is not an address.";
  }
  const { authority: { host, port }, space } = address;
  if (location.host !== host + (port === null ? "" : ":" + port)) {
    return "This page reads only targets on its own server.";
  }
  const found = await resolveSettled(driver, formatAddress(address));
  if (found.kind === "unavailable") throw new Error(targetBusy);
  if (found.kind !== "found") return "You cannot open the target.";
  if (space === null || found.target.kind !== "instance") {
    return "The target address does not name a pattern's instance.";
  }
  const api = await describeSettled(
    { describe: (id) => driver.describe(id, { space: found.space }) },
    found.entity,
  );
  const verb = api.exports.find((e) => e.name === name && e.kind === "verb");
  if (verb?.kind !== "verb") return "The target does not have this action.";
  if (verb.callable === "doesNotMeet") {
    return "Your role in the space does not allow this action.";
  }
  const lines = verb.event.kind === "record" &&
    argumentLines(verb.event.fields, args);
  if (!lines) return "The action does not take the proposed values.";
  const { origin } = verb;
  const runsOn = origin
    ? formatAddress({
      ...address,
      entity: { kind: "row", id: Uint8Array.fromHex(origin.instance) },
      tokens: [],
    })
    : found.canonical;
  const entries = (
    titles: { space?: string[]; target?: string[]; runsOn?: string[] },
  ): ReviewEntry[] => [
    { label: "Space", values: [...titles.space ?? [], space] },
    // An inherited action runs on another instance than the proposal names.
    ...(origin
      ? [{
        label: "Target",
        values: [...titles.target ?? [], found.canonical],
      }]
      : []),
    { label: "Runs on", values: [...titles.runsOn ?? [], runsOn] },
    { label: "Action", values: [shown(verb.name)] },
    ...(verb.description
      ? [{
        label: "What the pattern says about the action",
        values: [shown(verb.description)],
      }]
      : []),
    ...(lines.length ? [{ label: "Values", values: lines }] : []),
  ];
  // One request at a time, so that a session has one unanswered at most.
  const spaceTitle = await quoted(() => rootTitle(driver, space));
  const targetTitle = await quoted(() =>
    instanceTitle(driver, found.space, found.entity, api)
  );
  const providerTitle = origin && await quoted(async () =>
    await instanceTitle(
      driver,
      found.space,
      origin.instance,
      await driver.describe(origin.instance, { space: found.space }),
    )
  );
  const plan = origin?.planHash ?? api.planHash;
  return {
    details: entries({
      space: spaceTitle,
      target: targetTitle,
      runsOn: providerTitle ?? targetTitle,
    }),
    plan,
    action: JSON.stringify([plan, entries({})]),
  };
}

/** The entries that repeat what the proposal says about itself. */
function own({ delegate, summary }: ProposalText) {
  return [
    { label: "Proposed by the agent", values: [shown(delegate)] },
    { label: "Summary in the proposal", values: [shown(summary)] },
  ];
}

/** Shows the text of a proposal whose action the target does not describe. */
export function unread(
  proposal: ProposalText,
  reason = "The target has not been read yet.",
): TargetReview {
  return {
    details: [
      { label: reason, values: [] },
      { label: "Proposed target", values: [shown(proposal.target)] },
      { label: "Proposed action", values: [shown(proposal.verb)] },
      { label: "Proposed values", values: [shown(proposal.args)] },
      ...own(proposal),
    ],
  };
}

/** Describes what an agent proposes in the words of the target's server. */
async function reviewTarget(
  opening: Promise<DeviceConnection>,
  proposal: ProposalText,
): Promise<TargetReview> {
  try {
    const found = await describeTarget(await opening, proposal);
    return typeof found === "string"
      ? unread(proposal, found)
      : { ...found, details: [...found.details, ...own(proposal)] };
  } catch (error) {
    return error instanceof RowUnavailable
      ? unread(proposal, "You cannot open the target.")
      : { ...unread(proposal, targetBusy), retry: true };
  }
}

/**
 * Opens a session that only reads targets. The server answers the requests of
 * one session in order, and ends the session of a request for a space that it
 * cannot open. The session that shows and decides proposals is not affected.
 */
export function targetSession(open: () => Promise<DeviceConnection>) {
  const opening = open();
  return {
    read: (proposal: ProposalText) => reviewTarget(opening, proposal),

    /** Calls `next` once the session is open. It never opens after a failure. */
    opened(next: () => void) {
      opening.then(next, () => {});
    },

    /** Ends the session, also one that is still opening. */
    close() {
      opening.then(({ socket }) => socket.close(), () => {});
    },
  };
}
