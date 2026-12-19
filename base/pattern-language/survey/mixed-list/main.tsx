// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** A chat list over the same exports from independently authored members. */

// deno-lint-ignore cf-package/no-self-import -- This survey exercises the public authoring entry point.
import {
  type Confidential,
  type CurrentPrincipal,
  type Default,
  handler,
  type Integrity,
  pattern,
  type PatternState,
  type PerSession,
  type PerSpace,
  type PerUser,
  type RequiresIntegrity,
  UI,
  type Verb,
  type Writable,
} from "@commonfabric/pattern-language";

type Private<T> = Confidential<
  T,
  readonly [{
    type: "https://commonfabric.org/cfc/atom/User";
    subject: CurrentPrincipal;
  }]
>;

interface MessageDetails {
  fallback: string;
  note?: Private<string>;
}

interface ListMember {
  title: string;
  order: number;
  details: MessageDetails;
  seen: Writable<boolean>;
  markSeen: Verb<void>;
}

interface RowInput {
  member: ListMember;
  expanded: PerSession<Private<Default<boolean, false>>>;
}

const toggleDetails = handler<void, Pick<RowInput, "expanded">>((_, state) => {
  state.expanded = !state.expanded;
});

/** Adds occurrence-owned display state to a member's minimum. */
export const MixedMessageRow = pattern(
  (state: PatternState<RowInput>) => {
    const { member, expanded } = state;
    const toggle = toggleDetails(state);
    const body = member.details.fallback;
    return {
      toggle,
      [UI]: (
        <article>
          <h2>{member.title}</h2>
          <button type="button" onClick={toggle}>
            {expanded ? "Hide message" : "Show message"}
          </button>
          {expanded && <p>{body}</p>}
        </article>
      ),
    };
  },
);

interface ListInput {
  members: PerSpace<Default<ListMember[], []>>;
  limit: PerSession<Default<number, 30>>;
  selected?: PerSession<Private<ListMember>>;
}

const select = handler<
  { member?: ListMember },
  Pick<ListInput, "members" | "selected">
>(
  ({ member }, state) => {
    if (member !== undefined && !state.members.includes(member)) {
      throw new Error("Message unavailable.");
    }
    state.selected = member;
  },
);

const showMore = handler<void, Pick<ListInput, "limit">>((_, state) => {
  state.limit += 30;
});

const acknowledge = handler<{ member: ListMember }, Pick<ListInput, "members">>(
  ({ member }, { members }) => {
    const target = members.find((row) => row === member);
    if (target === undefined) throw new Error("Message unavailable.");
    target.markSeen();
  },
);

const setSeen = handler<
  { member: ListMember; seen: boolean },
  Pick<ListInput, "members">
>(
  ({ member, seen }, { members }) => {
    const target = members.find((row) => row === member);
    if (target === undefined) throw new Error("Message unavailable.");
    target.seen.set(seen);
  },
);

/** Lists the common interface and reads a personal field only for the selection. */
export const MixedList = pattern((state: PatternState<ListInput>) => {
  const { members, limit, selected } = state;
  const window = members.toSorted((a, b) => a.order - b.order).slice(-limit);
  const current = members.find((member) => member === selected);
  const choose = select(state);
  const mark = acknowledge(state);
  const seen = setSeen(state);
  return {
    window,
    select: choose,
    acknowledge: mark,
    setSeen: seen,
    [UI]: (
      <section>
        <h1>Conversation</h1>
        {members.length > window.length && (
          <button type="button" onClick={showMore(state)}>Show earlier</button>
        )}
        {window.map((member) => (
          <div>
            <MixedMessageRow member={member} />
            <button type="button" onClick={() => choose({ member })}>
              Open message
            </button>
          </div>
        ))}
        {current !== undefined && (
          <aside>
            <h2>{current.title}</h2>
            <p>{current.details.fallback}</p>
            {current.details.note !== undefined && (
              <p>{current.details.note}</p>
            )}
            <button type="button" onClick={() => mark({ member: current })}>
              Mark seen
            </button>
            {current.seen.get() && (
              <button
                type="button"
                onClick={() => seen({ member: current, seen: false })}
              >
                Mark unseen
              </button>
            )}
          </aside>
        )}
      </section>
    ),
  };
});

interface MemberState {
  order: number;
  details: MessageDetails;
  seen: PerUser<Writable<Private<boolean>>>;
}

type StoredTitleIntegrity = readonly [{
  type: "https://commonfabric.org/cfc/survey/mixed-list/StoredTitle";
}];

type ReviewedTitleIntegrity = readonly [{
  type: "https://commonfabric.org/cfc/atom/PolicyCertified";
  policy: "mixed-list-title-review";
}];

const markSeen = handler<void, Pick<MemberState, "seen">>((_, { seen }) =>
  seen.set(true)
);

/** Keeps the reader's seen state with the provider that owns it. */
function memberView<Title extends string>(title: Title, state: MemberState) {
  return {
    title,
    order: state.order,
    details: state.details,
    seen: state.seen,
    markSeen: markSeen(state),
    [UI]: <p>{state.details.fallback}</p>,
  } satisfies ListMember & { [UI]: object };
}

/** Provides a title carrying the stored field's declared integrity. */
export const StoredTitleMessage = pattern(
  (
    state: PatternState<
      MemberState & { title: Integrity<string, StoredTitleIntegrity> }
    >,
  ) => memberView(state.title, state),
);

/** Provides a title derived from stored fields. */
export const ComputedTitleMessage = pattern(
  (state: PatternState<MemberState & { subject: string; prefix: string }>) =>
    memberView(state.prefix + state.subject, state),
);

/** Provides a title from another instance's policy-certified export. */
export const BoundTitleMessage = pattern(
  (
    state: PatternState<
      MemberState & {
        source: { title: RequiresIntegrity<string, ReviewedTitleIntegrity> };
      }
    >,
  ) => memberView(state.source.title, state),
);
