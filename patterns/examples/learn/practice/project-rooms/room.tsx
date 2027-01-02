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
  headingStyle,
  type Job,
  line,
  type Paint,
  quiet,
  readEuros,
  readJob,
  section,
  type Sums,
  sumsOf,
  wrap,
} from "./paint.ts";

interface RoomState {
  name: string;
  paint: Default<Paint, "chalk">;
  jobs: Default<Job[], []>;
}

/** What a project reads of a room. */
export type RoomRef = InstanceRef<{ name: string; paint: Paint; sums: Sums }>;

const addJob = handler<{ line: string }, RoomState>(({ line }, s) => {
  const { what, price } = readJob(line);
  if (what === "") throw new Error("Write what there is to do.");
  if (what.length > 120) throw new Error("Use at most 120 letters.");
  if (s.jobs.length >= 80) throw new Error("A room has space for 80 jobs.");
  s.jobs.push({ what, price, done: false });
});

/** The event has the new state, so two people who tick at once agree. */
const setDone = handler<{ job: Job; done: boolean }, RoomState>(
  ({ job, done }) => {
    job.done = done;
    // Somebody can do a job that another person leaves out at the same time.
    if (done) job.out = false;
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

/**
 * A job that is done stays, because its price has been paid. Another one is only
 * marked, like a room in the project. If it left the list, a second quick press
 * would hit the job that moves up.
 */
const leaveOut = handler<{ job: Job; out: boolean }, RoomState>(
  ({ job, out }) => {
    if (job.done) throw new Error("This job is done and paid.");
    job.out = out;
  },
);

const rename = handler<{ name: string }, RoomState>(({ name }, s) => {
  const text = name.trim().slice(0, 40);
  if (text === "") throw new Error("A room needs a name.");
  s.name = text;
});

const choosePaint = handler<{ paint: Paint }, RoomState>(({ paint }, s) => {
  s.paint = paint;
});

function jobStyle(done: boolean, out: boolean): string {
  if (out) return `${wrap};color:var(--cf-theme-color-text-muted)`;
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
  const sums = sumsOf(s.jobs);
  return {
    name: s.name,
    paint: s.paint,
    sums,
    jobs: s.jobs,
    addJob: addJob(s),
    setDone: setDone(s),
    setPrice: setPrice(s),
    leaveOut: leaveOut(s),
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
            <h2 style={`margin:0;font-size:1.5rem;${wrap}`}>
              {canEdit
                ? (
                  <input
                    aria-label="Name of the room"
                    value={s.name}
                    style={headingStyle}
                    onChange={(e) => rename(s)({ name: e.value })}
                  />
                )
                : s.name}
            </h2>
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
            {euros(sums.cost)} in all, {euros(sums.paid)} paid
          </p>
          <div>
            {s.jobs.length === 0 && (
              <p style={quiet}>Nothing to do here. Enjoy the room.</p>
            )}
            {s.jobs.map((job) => (
              <div style={line}>
                <cf-checkbox
                  role="checkbox"
                  aria-label={`Done: ${job.what}`}
                  checked={job.done}
                  disabled={!canEdit || job.out === true}
                  onClick={() => setDone(s)({ job, done: !job.done })}
                />
                <span style={jobStyle(job.done, job.out === true)}>
                  {job.what}
                </span>
                {canEdit
                  ? (
                    <input
                      aria-label={`Price: ${job.what}`}
                      value={euros(job.price)}
                      style={`${fieldStyle};width:5.5rem;text-align:right`}
                      onChange={(e) => setPrice(s)({ job, text: e.value })}
                    />
                  )
                  : <span>{euros(job.price)}</span>}
                {canEdit && (
                  <cf-button
                    variant="ghost"
                    size="sm"
                    aria-label={job.out
                      ? `Put back: ${job.what}`
                      : `Leave out: ${job.what}`}
                    disabled={job.done}
                    onClick={() => leaveOut(s)({ job, out: !job.out })}
                  >
                    {job.out ? "Put back" : "Leave out"}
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
        </article>
      </cf-theme>
    ),
  };
});

/** With a default export, a room can also be installed without a project. */
export default Room;
