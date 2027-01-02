/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * A renovation as a card of paint strips, one for each room. A strip fills with
 * paint as the work gets done, and the top adds up what all rooms cost.
 *
 * Practice for level 6. Uses what 15, 21, 27 and 30 show. Each room is an
 * instance with its own page, in `room.tsx`. `actions.ts` has the handlers and
 * reads the rooms, and `paint.ts` has the colors and the prices.
 */

import {
  isUnavailable,
  myRole,
  pattern,
  type PatternState,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

import {
  addRoom,
  leaveOut,
  type Look,
  lookOf,
  nameProject,
  setBudget,
  startPage,
  type State,
  turnTo,
} from "./actions.ts";
import {
  euros,
  fieldStyle,
  headingStyle,
  paintStyle,
  percent,
  quiet,
  section,
  type Sums,
  wrap,
} from "./paint.ts";

function addUp(looks: readonly Look[]): Sums {
  let cost = 0;
  let paid = 0;
  let jobs = 0;
  let done = 0;
  for (const { sums } of looks) {
    cost += sums.cost;
    paid += sums.paid;
    jobs += sums.jobs;
    done += sums.done;
  }
  return { cost, paid, jobs, done };
}

function left(cost: number, budget: number): string {
  return cost > budget
    ? `${euros(cost - budget)} more than you have`
    : `${euros(budget - cost)} to spare`;
}

function progress({ sums, gone }: Look): string {
  if (gone) return "Page removed";
  if (sums.jobs === 0) return "No jobs yet";
  return `${sums.done} of ${sums.jobs} done`;
}

/** The strip that is open stands a little higher than the others. */
function stripStyle(open: boolean): string {
  const shift = open ? "-0.5rem" : "0rem";
  const border = open
    ? "var(--cf-theme-color-primary)"
    : "var(--cf-theme-color-border)";
  return `display:flex;flex-direction:column;min-width:0;padding:0;overflow:hidden;border:2px solid ${border};border-radius:0.375rem;background-color:var(--cf-theme-color-background);color:var(--cf-theme-color-text);box-shadow:0 3px 8px rgba(0,0,0,0.15);font-family:inherit;font-size:0.9375rem;text-align:left;cursor:pointer;transform:translateY(${shift})`;
}

export default pattern((s: PatternState<State>) => {
  const role = myRole();
  const canEdit = role === "owner" || role === "writer";
  const rooms = s.strips.filter((strip) => !strip.out);
  const looks = rooms.map((strip) =>
    lookOf(
      strip,
      s.pages.find((page) => page.strip === strip)?.room,
      s.ideas,
    )
  );
  const sums = addUp(looks);
  const shown = rooms.find((strip) => strip === s.open) ?? rooms.at(0);
  const room = s.pages.find((page) => page.strip === shown)?.room;
  const out = leaveOut(s);
  return {
    title: s.title,
    strips: s.strips,
    pages: s.pages,
    sums,
    startPage: startPage(s),
    addRoom: addRoom(s),
    leaveOut: out,
    setBudget: setBudget(s),
    [TITLE]: s.title,
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#3d4f63", dark: "#b9c8d8" } }}>
        <div style={`${section};gap:1.5rem;padding:1.5rem 0 3rem`}>
          <header style="display:flex;flex-wrap:wrap;align-items:center;justify-content:space-between;gap:1rem 2rem">
            <div style="flex:1 1 16rem;min-width:0">
              <h1 style="margin:0;font-size:1.25rem;font-weight:600">
                {canEdit
                  ? (
                    <input
                      aria-label="Name of the project"
                      value={s.title}
                      style={headingStyle}
                      onChange={(e) => nameProject(s)({ name: e.value })}
                    />
                  )
                  : s.title}
              </h1>
              <p
                role="status"
                style="margin:0.25rem 0 0;font-size:2.25rem;font-weight:700;line-height:1.15"
              >
                {percent(sums.done, sums.jobs)}% done
              </p>
              <p style={quiet}>{sums.done} of {sums.jobs} jobs</p>
            </div>
            <div style={`${section};gap:0.375rem;flex:1 1 20rem`}>
              <div style="display:flex;justify-content:space-between;gap:1rem">
                <strong>{euros(sums.cost)} planned</strong>
                <span>{left(sums.cost, s.budget)}</span>
              </div>
              <div
                aria-hidden="true"
                style="position:relative;height:1rem;overflow:hidden;border-radius:0.25rem;background-color:var(--cf-theme-color-border)"
              >
                <div
                  style={`position:absolute;left:0;top:0;bottom:0;width:${
                    percent(sums.cost, s.budget)
                  }%;background-color:var(--cf-theme-color-primary);opacity:0.4`}
                />
                <div
                  style={`position:absolute;left:0;top:0;bottom:0;width:${
                    percent(sums.paid, s.budget)
                  }%;background-color:var(--cf-theme-color-primary)`}
                />
              </div>
              <div style="display:flex;align-items:center;justify-content:space-between;gap:1rem">
                <span>{euros(sums.paid)} paid</span>
                {canEdit
                  ? (
                    <label>
                      of{" "}
                      <input
                        aria-label="Budget"
                        value={euros(s.budget)}
                        style={`${fieldStyle};width:6.5rem;text-align:right`}
                        onChange={(e) => setBudget(s)({ text: e.value })}
                      />
                    </label>
                  )
                  : <span>of {euros(s.budget)}</span>}
              </div>
            </div>
          </header>

          <div style="display:grid;grid-template-columns:repeat(auto-fit, minmax(6.5rem, 1fr));gap:0.75rem;padding-top:0.5rem">
            {rooms.map((strip) => {
              const look = lookOf(
                strip,
                s.pages.find((page) =>
                  page.strip === strip
                )?.room,
                s.ideas,
              );
              return (
                <button
                  type="button"
                  aria-label={`${look.name}: ${progress(look)}`}
                  aria-pressed={strip === shown}
                  style={stripStyle(strip === shown)}
                  onClick={() => turnTo(s)({ strip })}
                >
                  <span style="display:block;position:relative;width:100%;height:7rem;background-color:var(--cf-theme-color-surface)">
                    <span
                      style={paintStyle(
                        look.paint,
                        percent(look.sums.done, look.sums.jobs),
                      )}
                    />
                  </span>
                  <span style="display:grid;grid-template-columns:minmax(0, 1fr);gap:0.125rem;box-sizing:border-box;width:100%;padding:0.5rem">
                    <strong style="overflow:hidden;text-overflow:ellipsis;white-space:nowrap">
                      {look.name}
                    </strong>
                    <span>{euros(look.sums.cost)}</span>
                    <span style={quiet}>{progress(look)}</span>
                  </span>
                </button>
              );
            })}
          </div>

          {shown === undefined
            ? <p style={quiet}>No room yet. Which one is first?</p>
            : room === undefined
            ? (
              <section
                aria-label={shown.name}
                style={`${section};justify-items:start;width:100%;max-width:44rem;margin:0 auto`}
              >
                <h2 style="margin:0;font-size:1.5rem">{shown.name}</h2>
                {s.ideas.filter((idea) => idea.room === shown.name).map((
                  idea,
                ) => (
                  <p style="margin:0">
                    {idea.done ? "✓" : "○"} {idea.what}, {euros(idea.price)}
                  </p>
                ))}
                {canEdit && (
                  <cf-button
                    color="primary"
                    variant="solid"
                    onClick={() => startPage(s)({ strip: shown })}
                  >
                    Start the page of this room
                  </cf-button>
                )}
              </section>
            )
            : isUnavailable(room.sums)
            ? (
              <p style={`${quiet};text-align:center`}>
                Somebody has removed the page of this room.
              </p>
            )
            : <div style="contain:paint">{room}</div>}

          {shown !== undefined && (
            <div style="display:flex;flex-wrap:wrap;align-items:center;justify-content:center;gap:1rem">
              {room !== undefined && !isUnavailable(room.sums) && (
                <a href={room}>Open this room on its own</a>
              )}
              {canEdit && (
                <cf-button
                  variant="ghost"
                  size="sm"
                  onClick={() => out({ strip: shown, out: true })}
                >
                  Leave this room out
                </cf-button>
              )}
            </div>
          )}

          {canEdit && (
            <div style={`${section};width:100%;max-width:28rem;margin:0 auto`}>
              <cf-message-input
                aria-label="Another room"
                placeholder="Another room"
                buttonText="Add"
                oncf-send={(e) =>
                  addRoom(s)({ name: e.message })}
              />
            </div>
          )}

          {rooms.length < s.strips.length && (
            <section
              aria-label="Left out"
              style={`${section};width:100%;max-width:28rem;margin:0 auto`}
            >
              <h2 style="margin:0;font-size:1.125rem">Left out</h2>
              {s.strips.filter((strip) => strip.out).map((strip) => {
                const { name } = lookOf(
                  strip,
                  s.pages.find((page) => page.strip === strip)?.room,
                  s.ideas,
                );
                return (
                  <div style="display:flex;align-items:center;gap:0.75rem">
                    <span style={wrap}>{name}</span>
                    {canEdit && (
                      <button
                        type="button"
                        aria-label={`Put back: ${name}`}
                        style={`${fieldStyle};cursor:pointer`}
                        onClick={() => out({ strip, out: false })}
                      >
                        Put back
                      </button>
                    )}
                  </div>
                );
              })}
            </section>
          )}
        </div>
      </cf-theme>
    ),
  };
});
