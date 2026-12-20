// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** The open-task projection reads private notes only for the requested note order. */

// deno-lint-ignore cf-package/no-self-import -- This survey exercises the public authoring entry point.
import {
  type Default,
  handler,
  type InstanceRef,
  pattern,
  type PatternState,
  type PerSession,
  UI,
} from "@commonfabric/pattern-language";

/** Outputs used by the strict task listing. */
interface Work {
  /** Display title. */
  summary: string;

  /** Completed work leaves the list. */
  done: boolean;

  /** Fields with independent read policies at the source. */
  details: { due?: number; note: string };
}

/** Ordering chosen for this session. */
type Order = "earliest" | "latest" | "note";

/** Open work supplied independently of the heterogeneous conversation. */
interface Input {
  /** Live references to work items. */
  tasks: InstanceRef<Work>[];

  /** Strict sort selected by the reader. */
  order: PerSession<Default<Order, "earliest">>;
}

const sort = handler<{ order: Order }, Pick<Input, "order">>(
  ({ order }, state) => {
    state.order = order;
  },
);

/** Orders missing dates after every defined date in either direction. */
function compareDue(
  a: number | undefined,
  b: number | undefined,
  descending: boolean,
) {
  if (a === undefined) return b === undefined ? 0 : 1;
  if (b === undefined) return -1;
  return descending ? b - a : a - b;
}

/** Strict W5 listing that displays only the title and optional due date. */
export const TaskList = pattern((state: PatternState<Input>) => {
  const open = state.tasks.filter((task) => !task.done);
  const rows = state.order === "note"
    ? open.toSorted((a, b) =>
      a.details.note === b.details.note
        ? 0
        : a.details.note < b.details.note
        ? -1
        : 1
    )
    : state.order === "latest"
    ? open.toSorted((a, b) => compareDue(a.details.due, b.details.due, true))
    : open.toSorted((a, b) => compareDue(a.details.due, b.details.due, false));
  const choose = sort(state);
  return {
    sort: choose,
    [UI]: (
      <section>
        <button type="button" onClick={() => choose({ order: "earliest" })}>
          Earliest first
        </button>
        <button type="button" onClick={() => choose({ order: "latest" })}>
          Latest first
        </button>
        <button type="button" onClick={() => choose({ order: "note" })}>
          By note
        </button>
        {rows.map((row) => (
          <p>
            {row.summary} {row.details.due === undefined ||
                !(row.details.due >= -62135596800 &&
                  row.details.due < 253402300800)
              ? ""
              : new Date(row.details.due * 1000).toISOString().slice(0, 10)}
          </p>
        ))}
      </section>
    ),
  };
});
