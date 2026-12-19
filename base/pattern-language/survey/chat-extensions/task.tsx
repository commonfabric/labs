// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Task details carry independent field policies. */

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
  type Writable,
} from "@commonfabric/pattern-language";

import type { Participants } from "./interfaces.ts";

/** Reader assigned to this task. */
type Assignee = readonly [
  {
    type: "https://commonfabric.org/cfc/atom/User";
    subject: { input: "assignee" };
  },
];

/** Shared work and a separately labeled note. */
interface Input {
  /** Readers who may complete or reschedule the task. */
  participants: Principal[];

  /** Recipient of the private note. */
  assignee: Principal;

  /** Searchable title. */
  title: Confidential<string, Participants>;

  /** Completion shared by all appearances. */
  done: Confidential<Default<boolean, false>, Participants>;

  /** Last change in seconds. */
  activity: Confidential<number, Participants>;

  /** Pin available to any participant. */
  pinned: Writable<Confidential<Default<boolean, false>, Participants>>;

  /** Missing dates sort last. */
  due?: Confidential<number, Participants>;

  /** Instructions for the assignee. */
  note: Confidential<string, Assignee>;
}

const finish = handler<void, Input>((_, state, { issuer, time }) => {
  if (!state.participants.includes(issuer)) {
    throw new Error("Completion refused.");
  }
  if (!state.done) {
    state.done = true;
    state.activity = Math.max(time, state.activity + 1);
  }
});

const reschedule = handler<{ due?: number }, Input>(
  ({ due }, state, { issuer, time }) => {
    if (!state.participants.includes(issuer)) {
      throw new Error("Rescheduling refused.");
    }
    state.due = due;
    state.activity = Math.max(time, state.activity + 1);
  },
);

/** Work item with a participant-writable pin and assignee-only instructions. */
export const Task = pattern((
  state: PatternState<AllowListingSkip<Input>>,
  { viewer },
) => ({
  summary: state.title,
  activity: state.activity,
  pinned: state.pinned,
  details: { due: state.due, note: state.note },
  done: state.done,
  finish: finish(state),
  reschedule: reschedule(state),
  [UI]: (
    <section>
      {state.participants.includes(viewer) && (
        <div>
          {state.title} {state.due === undefined ||
              !(state.due >= -62135596800 && state.due < 253402300800)
            ? ""
            : new Date(state.due * 1000).toISOString().slice(0, 10)}
          {state.done
            ? <span>Done</span>
            : <button type="button" onClick={finish(state)}>Mark done</button>}
        </div>
      )}
      {state.assignee === viewer && <p>{state.note}</p>}
    </section>
  ),
}));
