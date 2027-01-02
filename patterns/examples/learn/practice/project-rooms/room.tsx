/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * One room of a renovation: its jobs, what they cost, and its paint.
 *
 * It is a whole pattern with a page of its own. It does not know the project
 * that made it, which reads only what `RoomRef` lists.
 */

import {
  type Default,
  handler,
  type InstanceRef,
  myRole,
  pattern,
  type PatternState,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

import {
  colorOf,
  euros,
  fieldStyle,
  line,
  type Paint,
  quiet,
  readEuros,
  readJob,
  section,
  wrap,
} from "./paint.ts";

interface Job {
  what: string;
  price: number;

  /** A job that is put off for later counts nowhere. A done one is paid. */
  state: "open" | "done" | "later";
}

interface RoomState {
  name: string;
  paint: Default<Paint, "chalk">;
  jobs: Default<Job[], []>;
}

/** What a project reads of a room. */
export type RoomRef = InstanceRef<{
  name: string;
  paint: Paint;
  cost: number;
  paid: number;
  jobCount: number;
  doneCount: number;
}>;

const addJob = handler<{ line: string }, RoomState>(({ line }, s) => {
  const { what, price } = readJob(line);
  if (what === "") throw new Error("Write what there is to do.");
  if (what.length > 120) throw new Error("Use at most 120 letters.");
  if (s.jobs.length >= 80) throw new Error("A room has space for 80 jobs.");
  s.jobs.push({ what, price, state: "open" });
});

/** The event has the new state, so two people who tick at once agree. */
const setState = handler<{ job: Job; state: Job["state"] }, RoomState>(
  ({ job, state }) => {
    job.state = state;
  },
);

const setPrice = handler<{ job: Job; text: string }, RoomState>(
  ({ job, text }) => {
    const price = readEuros(text);
    if (price === undefined) {
      throw new Error("Write whole euros, such as 1,200.");
    }
    job.price = price;
  },
);

/** Only a job that was put off can go, so one press never loses a job. */
const forget = handler<{ job: Job }, RoomState>(({ job }, s) => {
  if (job.state !== "later") throw new Error("This job is on the list again.");
  s.jobs.remove(job);
});

const rename = handler<{ name: string }, RoomState>(({ name }, s) => {
  const text = name.trim().slice(0, 40);
  if (text === "") throw new Error("A room needs a name.");
  s.name = text;
});

const choosePaint = handler<{ paint: Paint }, RoomState>(({ paint }, s) => {
  s.paint = paint;
});

function sum(jobs: readonly Job[]): number {
  let price = 0;
  for (const job of jobs) price += job.price;
  return price;
}

function jobStyle(done: boolean): string {
  return done ? `${wrap};text-decoration:line-through` : wrap;
}

function chipStyle(paint: Paint, chosen: boolean): string {
  const ring = chosen
    ? "var(--cf-theme-color-text)"
    : "var(--cf-theme-color-background)";
  return `box-sizing:border-box;width:2.25rem;height:2.25rem;padding:0;border:3px solid ${ring};border-radius:50%;background-color:${
    colorOf(paint)
  };cursor:pointer`;
}

export const Room = pattern((s: PatternState<RoomState>) => {
  const role = myRole();
  const canEdit = role === "owner" || role === "writer";
  const paints: Paint[] = [
    "sage",
    "lagoon",
    "clay",
    "ochre",
    "plum",
    "chalk",
  ];
  const planned = s.jobs.filter((job) => job.state !== "later");
  const done = s.jobs.filter((job) => job.state === "done");
  const later = s.jobs.filter((job) => job.state === "later");
  const cost = sum(planned);
  const paid = sum(done);
  const change = setState(s);
  const price = setPrice(s);
  const drop = forget(s);
  return {
    name: s.name,
    paint: s.paint,
    cost,
    paid,
    jobCount: planned.length,
    doneCount: done.length,
    jobs: s.jobs,
    addJob: addJob(s),
    setState: change,
    setPrice: price,
    forget: drop,
    rename: rename(s),
    [TITLE]: s.name,
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#3d4f63", dark: "#b9c8d8" } }}>
        <article
          style={`${section};gap:1rem;box-sizing:border-box;width:100%;max-width:44rem;margin:0 auto;padding:1.25rem 1rem;border-top:0.75rem solid ${
            colorOf(s.paint)
          };background-color:var(--cf-theme-color-background);color:var(--cf-theme-color-text)`}
        >
          <header style="display:flex;flex-wrap:wrap;align-items:center;justify-content:space-between;gap:0.5rem 1rem">
            <h2 style={`margin:0;font-size:1.5rem;${wrap}`}>{s.name}</h2>
            {canEdit && (
              <div role="group" aria-label="Paint" style="display:flex">
                {paints.map((paint) => (
                  <button
                    type="button"
                    aria-label={`Paint it ${paint}`}
                    aria-pressed={paint === s.paint}
                    style={chipStyle(paint, paint === s.paint)}
                    onClick={() => choosePaint(s)({ paint })}
                  />
                ))}
              </div>
            )}
          </header>
          <p role="status" style={quiet}>
            {euros(cost)} in all, {euros(paid)} paid
          </p>
          <div>
            {planned.length === 0 && (
              <p style={quiet}>Nothing to do here. Enjoy the room.</p>
            )}
            {planned.map((job) => (
              <div style={line}>
                <cf-checkbox
                  role="checkbox"
                  aria-label={`Done: ${job.what}`}
                  checked={job.state === "done"}
                  disabled={!canEdit}
                  onClick={() =>
                    change({
                      job,
                      state: job.state === "done" ? "open" : "done",
                    })}
                />
                <span style={jobStyle(job.state === "done")}>{job.what}</span>
                {canEdit
                  ? (
                    <input
                      aria-label={`Price: ${job.what}`}
                      value={euros(job.price)}
                      style={`${fieldStyle};width:5.5rem;text-align:right`}
                      onChange={(e) => price({ job, text: e.value })}
                    />
                  )
                  : <span>{euros(job.price)}</span>}
                {canEdit && (
                  <cf-button
                    variant="ghost"
                    size="sm"
                    aria-label={`Not now: ${job.what}`}
                    onClick={() => change({ job, state: "later" })}
                  >
                    Not now
                  </cf-button>
                )}
              </div>
            ))}
          </div>
          {canEdit && (
            <cf-message-input
              aria-label="New job"
              placeholder="Sand the floor, 300"
              buttonText="Add"
              oncf-send={(e) => addJob(s)({ line: e.message })}
            />
          )}
          {later.length > 0 && (
            <details>
              <summary>Put off until later: {later.length}</summary>
              {later.map((job) => (
                <div style={`${line};flex-wrap:wrap`}>
                  <span style={wrap}>{job.what}, {euros(job.price)}</span>
                  {canEdit && (
                    <cf-button
                      variant="outline"
                      size="sm"
                      aria-label={`Do it after all: ${job.what}`}
                      onClick={() => change({ job, state: "open" })}
                    >
                      Do it after all
                    </cf-button>
                  )}
                  {canEdit && (
                    <cf-button
                      variant="ghost"
                      size="sm"
                      aria-label={`Forget it: ${job.what}`}
                      onClick={() => drop({ job })}
                    >
                      Forget it
                    </cf-button>
                  )}
                </div>
              ))}
            </details>
          )}
          {canEdit && (
            <details>
              <summary>Give the room another name</summary>
              <input
                aria-label="Name of the room"
                value={s.name}
                style={`${fieldStyle};width:100%`}
                onChange={(e) => rename(s)({ name: e.value })}
              />
            </details>
          )}
        </article>
      </cf-theme>
    ),
  };
});

/** With a default export, a room can also be installed without a project. */
export default Room;
