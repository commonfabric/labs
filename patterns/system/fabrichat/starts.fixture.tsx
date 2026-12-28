// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Exercises grant validation and retention independently of shell review. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type Principal,
  type RequiresOwner,
  UI,
} from "@commonfabric/pattern-language";

import {
  beginStart,
  created,
  moveShortcut,
  outcomes,
  type Proposal,
  reserveProposal,
  reserveStart,
  selection,
  type Starts,
} from "./starts.ts";

/** Fixed proposal for exercising the manager's callback checks. */
type Inputs = Starts & {
  /** Proposal awaiting a result. */
  prepared: Default<boolean, false>;
  proposals: Default<Proposal[], []>;
  titleInput: Default<number, 1>;
};

const prepareNext = handler<void, Inputs>((_, s) => {
  const proposal = s.proposals.at(0);
  if (proposal === undefined) throw new Error("No proposal.");
  proposal.session = beginStart(s);
  s.prepared = true;
});

/** Prepares a proposal as the manager does, after an earlier one was discarded. */
const propose = handler<{ title: string; recipient?: Principal }, Inputs>(
  ({ title, recipient }, s) => {
    const session = reserveProposal(s);
    s.proposals.push({
      title,
      direct: recipient !== undefined,
      recipient,
      session,
    });
    s.prepared = true;
  },
);

/** Fills a session with callbacks at one clock tick. */
const batch = handler<RequiresOwner<{ roots: string[] }>, Starts>(
  ({ roots }, s, { time }) => {
    const session = beginStart(s);
    for (const root of roots) {
      reserveStart(s, time);
      s.requests.push({ root, at: time, session });
    }
  },
);

/** Binds the manager's outcome scopes without access to a Home or shell. */
export const Delivery = pattern((s: PatternState<Inputs>, { viewer }) => {
  const move = moveShortcut(s);
  const results = outcomes(s.requests, s.startSession);
  const rooms = s.rooms.filter((r) => !r.deleted);
  return {
    [UI]: (
      <div>
        {rooms.map((room) => (
          <button
            type="button"
            onClick={() => move({ room, deleted: true })}
          >
            Remove from list
          </button>
        ))}
      </div>
    ),
    created: created(s),
    prepareNext: prepareNext(s),
    propose: propose(s),
    proposed: s.prepared ? s.proposals.at(-1)?.title : undefined,
    rooms: rooms.map((r) => ({ title: r.title, direct: r.peer !== undefined })),
    selected: selection(s.rooms, s.selected, results.at(0))?.address,
    batch: batch(s),
    recipient: s.proposals.at(0)?.recipient ?? viewer,
    requests: s.requests.map((r) => ({ root: r.root, at: r.at })),
    startOutcomes: results.map((r) => ({
      root: r.root,
      at: r.at,
    })),
  };
});
