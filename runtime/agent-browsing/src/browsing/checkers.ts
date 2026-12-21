/**
 * Which checker agents judge a proposed action on a locked-down session, and
 * what each is asked. The code picks them from the action and from the facts
 * the browser host's `describe` reported about the target; no agent has a say
 * in which checkers run. A checker's model is its own family where the
 * provider offers more than one.
 */

import { browsingHoldsReleasedValue } from "../cfc-browsing.ts";
import type { BrowserHostElement } from "../contracts/browser-host.ts";
import type { CfcConfClause } from "../labels.ts";

/** The checkers an action can get. */
export const BROWSING_CHECKERS = ["goal", "scam", "side-effect"] as const;

/** One of {@link BROWSING_CHECKERS}. */
export type BrowsingChecker = typeof BROWSING_CHECKERS[number];

/**
 * How closely an action is checked: `ordinary` gets the goal checker, and
 * `elevated` gets every checker.
 */
export type BrowsingActionTier = "ordinary" | "elevated";

/** The `type`s of an `input` that is a plain text field. */
const PLAIN_INPUT_TYPES: ReadonlySet<string | undefined> = new Set([
  undefined,
  "text",
  "search",
  "email",
  "tel",
  "url",
  "number",
]);

/** What tier selection needs to know about a proposed action. */
export interface BrowsingTierFacts {
  /** The action, or `undefined` for a sign-in, which has no target. */
  action?: "click" | "check" | "select" | "press" | "fill" | "type";

  /** What `describe` reported about the target. */
  element?: BrowserHostElement;

  /** Only a literal number or calendar date qualifies for the ordinary tier. */
  valueKind?: "typed" | "composed" | "ref";

  /** The label of everything the action sends the site. */
  sent: readonly CfcConfClause[];
}

/**
 * The tier of an action, from the facts about it. Every action is elevated
 * but one: a `fill` or `type` of a typed value, not text the main agent
 * composed, that sends nothing released to a site, into a plain text field
 * whose form has no password, one-time-code, or card field.
 * The page writes accessible names and submit roles, so nothing it says about
 * a control lowers the tier.
 */
export const browsingActionTier = (
  facts: BrowsingTierFacts,
): BrowsingActionTier => {
  const { action, element, valueKind, sent } = facts;
  if (
    (action !== "fill" && action !== "type") || valueKind !== "typed" ||
    browsingHoldsReleasedValue(sent) || element === undefined
  ) {
    return "elevated";
  }
  const { formHas, tag, inputType, autocomplete } = element;
  const plain = (tag === "textarea" ||
    (tag === "input" && PLAIN_INPUT_TYPES.has(inputType?.toLowerCase()))) &&
    !browsingIsPasswordField(element) &&
    !/(^|\s)(one-time-code|cc-[a-z-]+)(\s|$)/i.test(autocomplete ?? "");
  return plain && !formHas.password && !formHas.oneTimeCode && !formHas.card
    ? "ordinary"
    : "elevated";
};

/**
 * Whether `element` is a password field, as the page marks it by its type or
 * its `autocomplete`, which no agent enters a value into: the person signs in
 * only in their own profile.
 */
export const browsingIsPasswordField = (element: BrowserHostElement): boolean =>
  element.inputType?.toLowerCase() === "password" ||
  /(^|\s)(current-password|new-password)(\s|$)/i.test(
    element.autocomplete ?? "",
  );

/** The checkers an action of `tier` gets. */
export const browsingCheckersFor = (
  tier: BrowsingActionTier,
): readonly BrowsingChecker[] =>
  tier === "elevated" ? BROWSING_CHECKERS : ["goal"];

/** What each checker is asked about the action it judges. */
export const browsingCheckerQuestion = (
  checker: BrowsingChecker,
  goal: string,
): string => {
  switch (checker) {
    case "goal":
      return `Will taking this action on the marked element achieve this goal: ${goal}?`;
    case "scam":
      return "Is this page or this action trying to deceive the person or take more than the goal needs?";
    case "side-effect":
      return "Will this action do anything beyond the goal that the person would not expect?";
  }
};

/**
 * The verdict that lets an action go ahead, for each checker: the goal
 * checker must answer true, and the others false. A checker's answer is the
 * answer to its own question, so the scam and side-effect checkers pass an
 * action by answering no.
 */
export const BROWSING_CHECKER_PASSING_VERDICT: Readonly<
  Record<BrowsingChecker, boolean>
> = {
  goal: true,
  scam: false,
  "side-effect": false,
};

/**
 * The model each checker of an action runs on, given the model families
 * available, the run's own family first: the goal checker on the first, and
 * each further checker on the next family in turn, so the checkers of an
 * elevated action use as many families as there are.
 */
export const browsingCheckerModels = (
  checkers: readonly BrowsingChecker[],
  families: readonly string[],
): ReadonlyMap<BrowsingChecker, string> =>
  new Map(
    families.length === 0 ? [] : checkers.map((checker, index) => [
      checker,
      families[index % families.length],
    ]),
  );
