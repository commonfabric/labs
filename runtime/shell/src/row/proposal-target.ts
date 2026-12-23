/**
 * What the server says about the action that a proposal names. An agent wrote
 * the proposal, so its address, verb and arguments are shown only as the
 * target's own description has them.
 */

import {
  formatAddress,
  parseAddressLenient,
} from "@commonfabric/client/address";
import type { InterfaceField } from "@commonfabric/client/protocol";
import type { DeviceConnection } from "@commonfabric/lib-shell/row";

import { RowUnavailable } from "../../../client/src/driver/mod.ts";
import { rootTitle } from "./membership.ts";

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
  readonly title: string;
  readonly details: string;

  /**
   * The plan of the target that has the shown action. Absent where the action
   * cannot be approved, and `details` then says why.
   */
  readonly plan?: string;
}

/**
 * Characters that could make one text look like another: controls, line
 * separators, and format characters such as marks of the text direction.
 */
const hidden = /[\p{Cc}\p{Cf}\p{Zl}\p{Zp}]/gu;

/** Writes any value on one line, with hidden characters as escapes. */
function shown(value: unknown) {
  return JSON.stringify(value).replace(
    hidden,
    (c) => "\\u{" + c.codePointAt(0)!.toString(16) + "}",
  );
}

/** Pairs each proposed argument with a field that the action takes. */
function pairs(fields: readonly InterfaceField[], text: string) {
  let args: unknown;
  try {
    args = JSON.parse(text);
  } catch {
    return;
  }
  if (typeof args !== "object" || args === null || Array.isArray(args)) return;
  const given = new Map(Object.entries(args));
  const known = fields.filter((field) => given.has(field.name));
  if (
    known.length !== given.size ||
    fields.some((field) => !field.optional && !given.has(field.name))
  ) return;
  return known.map(({ name }) => [name, given.get(name)] as const);
}

/** Reads the target's description, or says why the action cannot be shown. */
async function describeTarget(
  { driver }: DeviceConnection,
  { args, target, verb: name }: ProposalText,
) {
  let address;
  try {
    address = parseAddressLenient(target);
  } catch {
    return "The target is not an address.";
  }
  const { host, port } = address.authority;
  if (location.host !== host + (port === null ? "" : ":" + port)) {
    return "The target is on another server.";
  }
  const { space } = address;
  const found = await driver.resolve(formatAddress(address));
  if (found.kind === "unavailable") return "The target cannot be read now.";
  if (
    space === null || found.kind !== "found" ||
    found.target.kind !== "instance"
  ) return "You cannot open the target.";
  const api = await driver.describe(found.entity, { space: found.space });
  const verb = api.exports.find((e) => e.name === name && e.kind === "verb");
  if (verb?.kind !== "verb") return "The target does not have this action.";
  if (verb.callable === "doesNotMeet") {
    return "Your role in the space does not allow this action.";
  }
  const values = verb.event.kind === "record" &&
    pairs(verb.event.fields, args);
  if (!values) return "The action does not take the proposed values.";
  const title = await rootTitle(driver, space).catch(() => undefined);
  return {
    place: title?.trim() ? shown(title) : space,
    lines: [
      "Space: " + space,
      "Action: " + shown(verb.name),
      ...(verb.description
        ? ["What the pattern says about it: " + shown(verb.description)]
        : []),
      ...values.map(([field, value]) => `  ${shown(field)}: ${shown(value)}`),
    ],
    plan: verb.origin?.planHash ?? api.planHash,
  };
}

/** Describes what an agent proposes in the words of the target's server. */
export async function reviewTarget(
  connection: DeviceConnection,
  proposal: ProposalText,
): Promise<TargetReview> {
  const found = await describeTarget(connection, proposal).catch((error) =>
    error instanceof RowUnavailable
      ? "You cannot open the target."
      : "The target cannot be read now."
  );
  const agent = [
    "Agent: " + shown(proposal.delegate),
    "The agent's explanation: " + shown(proposal.summary),
  ];
  if (typeof found !== "string") {
    return {
      title: "Your agent wants to run an action in " + found.place,
      details: [...found.lines, ...agent].join("\n"),
      plan: found.plan,
    };
  }
  return {
    title: "Your agent wants to run an action",
    details: [
      found,
      "Proposed target: " + shown(proposal.target),
      "Proposed action: " + shown(proposal.verb),
      "Proposed values: " + shown(proposal.args),
      ...agent,
    ].join("\n"),
  };
}
