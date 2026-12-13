/** Publishes the available choices of a lunch poll. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
} from "@commonfabric/pattern-language";

interface Poll {
  options: Default<{ title: string }[], []>;
}

const addOption = handler<{ detail: { value: string } }, Poll>(
  ({ detail }, state) => {
    if (
      detail.value.trim() === "" ||
      state.options.some((row) => row.title === detail.value)
    ) throw new Error("Enter a distinct option.");
    state.options.push({ title: detail.value });
  },
);

/** Lets writers propose choices for the group. */
export const LunchPoll = pattern((s: PatternState<Poll>) => ({
  options: s.options.map((row) => ({ title: row.title })),
  addOption: addOption(s),
}));
