/** Membership evidence comes from the trusted component that drew the act. */
import { parseDid } from "@commonfabric/identity/peer";
import type { Act } from "../trusted/interaction.ts";
import { spaceArguments, spaceVerbs } from "../protocol/space.ts";
import type { ResultValue } from "../protocol/outcome.ts";

const drawn = new WeakMap<Element, Act>();

/** Remember only acts whose complete description is on screen. */
export function recordAccess(
  element: Element,
  fields: ReadonlyMap<string, unknown>,
  destination?: string,
) {
  drawn.delete(element);
  const space = destination && parseDid(destination);
  if (!space) return;
  const act = fields.get("accessAct");
  if (act === "delete") {
    drawn.set(element, {
      space,
      verb: spaceVerbs.delete,
      terms: spaceArguments(new Map([[1, { kind: "bytes", value: space }]])),
    });
    return;
  }
  const subject = fields.get("accessSubject");
  if (typeof subject !== "string") return;
  const person = subject === "everyone" ? new Uint8Array() : parseDid(subject);
  if (!person) return;
  const args = new Map<number, ResultValue>([[1, {
    kind: "bytes",
    value: person,
  }]]);
  if (act === "give") {
    const role = fields.get("accessRole");
    const value = role === "reader"
      ? 1
      : role === "writer"
      ? 2
      : role === "owner"
      ? 3
      : undefined;
    if (!value) return;
    args.set(2, { kind: "enum", value });
  } else if (act !== "take") return;
  drawn.set(element, {
    space,
    verb: act === "give" ? spaceVerbs.grant : spaceVerbs.revoke,
    terms: spaceArguments(args),
  });
}

/** Preserve the order of the control's displays in the signed review. */
export function accessActs(
  control: Element,
  disclosed?: ReadonlySet<Node>,
): Act[] {
  return [...control.querySelectorAll("cf-access")].flatMap((node) =>
    !disclosed || disclosed.has(node) ? drawn.get(node) ?? [] : []
  );
}
