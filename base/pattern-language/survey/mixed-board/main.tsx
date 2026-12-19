// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** A board whose providers share a stable card interface. */

// deno-lint-ignore cf-package/no-self-import -- This survey exercises the public authoring entry point.
import {
  type Confidential,
  type CurrentPrincipal,
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSession,
  type PerSpace,
  type Principal,
  searchText,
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
type Status = "open" | "doing" | "done";

interface Card {
  title: string;
  status: Status;
  order: number;
  summary: string;
  statusField: Writable<Status>;
  rename: Verb<{ title: string }>;
}

interface Editor {
  principal: Principal;
}

interface Board {
  owner: Principal;
  editors: PerSpace<Default<Editor[], []>>;
  members: PerSpace<Default<Card[], []>>;
  query: PerSession<Private<Default<string, "">>>;
  only?: PerSession<Status>;
  sort: PerSession<Default<"manual" | "provider", "manual">>;
  limit: PerSession<Default<number, 30>>;
  selected?: PerSession<Private<Card>>;
  moving?: PerSession<Private<Card>>;
}

type Access = Pick<Board, "owner" | "editors">;

/** Decides who can change the board's shared order. */
function canEdit({ owner, editors }: Access, principal: Principal): boolean {
  return owner === principal ||
    editors.some((editor) => editor.principal === principal);
}

/** Resolves a card from the board before using any of its provider exports. */
function requireMember(cards: Card[], card: Card): Card {
  const member = cards.find((row) => row === card);
  if (member === undefined) throw new Error("Card unavailable.");
  return member;
}

type Destination =
  | { kind: "end"; status: Status }
  | { kind: "before" | "after"; status: Status; anchor: Card };

type MoveState = Access & Pick<Board, "members">;

/** Repositions an occurrence and writes the destination through the member. */
function moveMember(
  state: PatternState<MoveState>,
  issuer: Principal,
  card: Card,
  destination: Destination,
): void {
  if (!canEdit(state, issuer)) {
    throw new Error("The board is read-only for you.");
  }
  const source = requireMember(state.members, card);
  const { status } = destination;
  if (destination.kind === "end") {
    const last = state.members.findLast((member) =>
      member !== source && member.status === status
    );
    if (last !== undefined) state.members.moveAfter(source, last);
  } else {
    const anchor = requireMember(state.members, destination.anchor);
    if (anchor.status !== status) throw new Error("The destination moved.");
    if (source === anchor) return;
    if (destination.kind === "before") {
      state.members.moveBefore(source, anchor);
    } else state.members.moveAfter(source, anchor);
  }
  if (source.status !== status) source.statusField.set(status);
}

const move = handler<
  { card: Card; destination: Destination },
  MoveState & Pick<Board, "moving">
>(
  ({ card, destination }, state, { issuer }) => {
    moveMember(state, issuer, card, destination);
    state.moving = undefined;
  },
);

const drop = handler<
  { detail: { sourceCell: Card } },
  MoveState & { destination: Destination }
>(({ detail: { sourceCell } }, state, { issuer }) =>
  moveMember(state, issuer, sourceCell, state.destination)
);

const pickUp = handler<
  { card?: Card },
  Access & Pick<Board, "members" | "moving">
>(
  ({ card }, state, { issuer }) => {
    if (!canEdit(state, issuer)) {
      throw new Error("The board is read-only for you.");
    }
    state.moving = card === undefined
      ? undefined
      : requireMember(state.members, card);
  },
);

const openCard = handler<{ card?: Card }, Pick<Board, "members" | "selected">>(
  ({ card }, state) => {
    state.selected = card === undefined
      ? undefined
      : requireMember(state.members, card);
  },
);

const editCard = handler<
  { card: Card; title: string },
  Access & Pick<Board, "members">
>(
  ({ card, title }, state, { issuer }) => {
    if (!canEdit(state, issuer)) {
      throw new Error("The board is read-only for you.");
    }
    requireMember(state.members, card).rename({ title });
  },
);

const setQuery = handler<
  { detail: { value: string } },
  Pick<Board, "query" | "moving">
>(({ detail: { value } }, state) => {
  state.query = value;
  state.moving = undefined;
});

const filterBoard = handler<
  { query: string; only?: Status; sort: Board["sort"] },
  Pick<Board, "query" | "only" | "sort" | "moving">
>(({ query, only, sort }, state) => {
  state.query = query;
  state.only = only;
  state.sort = sort;
  state.moving = undefined;
});

const showMore = handler<void, Pick<Board, "limit">>((_, state) => {
  state.limit += 30;
});

interface CardRowInput {
  card: Card;
  expanded: PerSession<Private<Default<boolean, false>>>;
}

const toggleCard = handler<void, Pick<CardRowInput, "expanded">>((_, state) => {
  state.expanded = !state.expanded;
});

/** Frames a card with occurrence-owned detail state. */
export const MixedBoardCard = pattern((state: PatternState<CardRowInput>) => ({
  [UI]: (
    <article>
      <h3>{state.card.title}</h3>
      <button type="button" onClick={toggleCard(state)}>
        {state.expanded ? "Hide summary" : "Show summary"}
      </button>
      {state.expanded && <p>{state.card.summary}</p>}
    </article>
  ),
}));

/** Groups and windows heterogeneous members through their common interface. */
export const MixedBoard = pattern((state: PatternState<Board>, { viewer }) => {
  const { members, query, limit, only, sort, selected, moving } = state;
  const text = query.trim();
  const editable = canEdit(state, viewer);
  const canMove = editable && sort === "manual" && text === "" &&
    only === undefined;
  const statuses: Status[] = ["open", "doing", "done"];
  const matched = text === ""
    ? members
    : searchText(members, text, { fields: (row) => [row.title, row.summary] })
      .map(({ row }) => row);
  const ordered = sort === "provider" && text === ""
    ? matched.toSorted((a, b) => a.order - b.order)
    : matched;
  const columns = statuses.filter((status) =>
    only === undefined || only === status
  ).map((status) => {
    const cards = ordered.filter((card) => card.status === status);
    return { status, count: cards.length, cards: cards.slice(0, limit) };
  });
  const current = members.find((card) => card === selected);
  const moveCard = move(state);
  const choose = openCard(state);
  const pick = pickUp(state);
  const edit = editCard(state);
  const access = { owner: state.owner, editors: state.editors, members };
  return {
    columns,
    move: moveCard,
    pickUp: pick,
    openCard: choose,
    editCard: edit,
    filterBoard: filterBoard(state),
    showMore: showMore(state),
    [UI]: (
      <section>
        <h1>Board</h1>
        <cf-input
          aria-label="Search cards"
          value={query}
          oncf-input={setQuery(state)}
        />
        {canMove && moving !== undefined && (
          <button
            type="button"
            onClick={() => pick({})}
          >
            Cancel move
          </button>
        )}
        {columns.map(({ status, count, cards }) => (
          <section>
            <h2>{status} ({count})</h2>
            {cards.map((card) => (
              <div>
                <cf-drop-zone
                  accept="board-card"
                  oncf-drop={canMove
                    ? drop({
                      ...access,
                      destination: { kind: "before", status, anchor: card },
                    })
                    : undefined}
                >
                  <cf-drag-source
                    type="board-card"
                    $cell={card}
                    disabled={!canMove}
                  >
                    <MixedBoardCard card={card} />
                  </cf-drag-source>
                </cf-drop-zone>
                <button type="button" onClick={() => choose({ card })}>
                  Open card
                </button>
                {canMove && (
                  moving === undefined
                    ? (
                      <button type="button" onClick={() => pick({ card })}>
                        Move card
                      </button>
                    )
                    : moving !== card && (
                      <button
                        type="button"
                        onClick={() =>
                          moveCard({
                            card: moving,
                            destination: {
                              kind: "before",
                              anchor: card,
                              status,
                            },
                          })}
                      >
                        Move here
                      </button>
                    )
                )}
              </div>
            ))}
            {canMove && (
              <cf-drop-zone
                accept="board-card"
                oncf-drop={drop({
                  ...access,
                  destination: { kind: "end", status },
                })}
              >
                <p>Drop at end of {status}</p>
              </cf-drop-zone>
            )}
            {canMove && moving !== undefined && (
              <button
                type="button"
                onClick={() =>
                  moveCard({
                    card: moving,
                    destination: { kind: "end", status },
                  })}
              >
                Move to end of {status}
              </button>
            )}
          </section>
        ))}
        {columns.some((column) => column.count > column.cards.length) && (
          <button type="button" onClick={showMore(state)}>
            Show more cards
          </button>
        )}
        {current !== undefined && (
          <aside>
            <h2>{current.title}</h2>
            <p>{current.summary}</p>
            {editable && (
              <cf-input
                aria-label="Rename card"
                value={current.title}
                oncf-submit={(event: { detail: { value: string } }) =>
                  edit({ card: current, title: event.detail.value })}
              />
            )}
            <button type="button" onClick={() => choose({})}>Close card</button>
          </aside>
        )}
      </section>
    ),
  };
});

interface Provider {
  owner: Principal;
  title: Writable<string>;
  status: Writable<Status>;
  order: number;
  summary: string;
}

const rename = handler<{ title: string }, Pick<Provider, "owner" | "title">>(
  ({ title }, state, { issuer }) => {
    if (issuer !== state.owner) {
      throw new Error("Only the card owner can rename it.");
    }
    const name = title.trim();
    if (name === "") throw new Error("Name the card.");
    state.title.set(name);
  },
);

/** Provides editable card exports from a bound title and status. */
export const TopicCard = pattern((state: PatternState<Provider>) => ({
  title: state.title.get(),
  status: state.status.get(),
  statusField: state.status,
  order: state.order,
  summary: state.summary,
  rename: rename(state),
  [UI]: <p>{state.summary}</p>,
}));

/** Provides the same card exports with a summary derived from two fields. */
export const ChecklistCard = pattern(
  (
    state: PatternState<
      Omit<Provider, "summary"> & { done: number; total: number }
    >,
  ) => {
    const summary = `${state.done} of ${state.total} complete`;
    return {
      title: state.title.get(),
      status: state.status.get(),
      statusField: state.status,
      order: state.order,
      summary,
      rename: rename(state),
      [UI]: <p>{summary}</p>,
    } satisfies Card & { [UI]: object };
  },
);
