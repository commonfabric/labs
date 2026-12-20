// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** A checklist counts completed items shared by the participants. */

// deno-lint-ignore cf-package/no-self-import -- This survey exercises the public authoring entry point.
import {
  type AllowListingSkip,
  type Confidential,
  type Default,
  handler,
  pattern,
  type PatternState,
  type Principal,
  UI,
} from "@commonfabric/pattern-language";

import type { Participants } from "./interfaces.ts";

/** One independently addressable item. */
interface Item {
  /** Description displayed beside the control. */
  title: string;

  /** Shared completion state. */
  done: Default<boolean, false>;
}

/** Rows and write access for one checklist. */
interface Input {
  /** People allowed to toggle an item. */
  participants: Principal[];

  /** Shared work in display order. */
  items: Confidential<Item[], Participants>;

  /** Time of the last toggle. */
  activity: Confidential<number, Participants>;
}

const toggle = handler<{ item: Item }, Input>(
  ({ item }, state, { issuer, time }) => {
    if (!state.participants.includes(issuer) || !state.items.includes(item)) {
      throw new Error("Change refused.");
    }
    item.done = !item.done;
    state.activity = Math.max(time, state.activity + 1);
  },
);

/** Shared checklist with a live completion count. */
export const Checklist = pattern(
  (state: PatternState<AllowListingSkip<Input>>, { viewer }) => {
    const done = state.items.filter((row) => row.done).length;
    const change = toggle(state);
    return {
      summary: `${done} of ${state.items.length} done`,
      activity: state.activity,
      toggle: change,
      [UI]: (
        <section>
          {state.participants.includes(viewer) &&
            state.items.map((item) => (
              <button
                type="button"
                onClick={() => change({ item })}
              >
                {item.done ? "✓" : "○"} {item.title}
              </button>
            ))}
        </section>
      ),
    };
  },
);
