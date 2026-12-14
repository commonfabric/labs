/** Prepares a model prompt and totals the amounts offered by a budget. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
} from "@commonfabric/pattern-language";

/** Omits the entire prompt until a topic is available. */
export function promptAbout(
  topic: string | undefined,
  request: string,
  details?: string,
): string {
  const subject = topic ?? "";
  return subject === "" ? "" : `${request}${subject}${details ?? ""}`;
}

/** One budget line, with an amount when known. */
interface Item {
  /** Cost assigned to this line. */
  amount?: number;
}

/** Counts missing amounts as zero. */
export function totalAmount(items: readonly Item[]): number {
  return items.reduce((sum, item) => sum + (item.amount || 0), 0);
}

/** Ingredients for one model request. */
interface Request {
  /** Subject whose absence suppresses generation. */
  topic?: string;

  /** Instruction before the subject. */
  request: string;

  /** Optional qualification after the subject. */
  details?: string;
}

/** A proposed budget. */
interface Input {
  /** Current request, empty when there is no topic. */
  prompt: Default<string, "">;

  /** Estimates in insertion order. */
  items: Default<Item[], []>;
}

const prepare = handler<Request, Input>((e, s) => {
  s.prompt = promptAbout(e.topic, e.request, e.details);
});

const add = handler<{ amount?: number }, Input>((e, s) => {
  s.items.push({ amount: e.amount });
});

/** Exposes the prepared prompt and the current cost as a running total. */
export default pattern((s: PatternState<Input>) => ({
  prompt: s.prompt,
  prepare: prepare(s),
  add: add(s),
  count: s.items.length,
  total: totalAmount(s.items),
}));
