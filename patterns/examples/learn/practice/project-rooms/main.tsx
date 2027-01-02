/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * A renovation as a card of paint strips, one for each room. A strip fills with
 * paint as the work gets done, and the top adds up what all rooms cost.
 *
 * Practice for level 6. Uses what 15, 21, 27, 28 and 30 show. Each room is an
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
  bringRoom,
  leaveOut,
  type Look,
  lookOf,
  setBudget,
  startPage,
  type State,
  turnTo,
} from "./actions.ts";
import {
  euros,
  fieldStyle,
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
  for (const look of looks) {
    cost += look.cost;
    paid += look.paid;
    jobs += look.jobCount;
    done += look.doneCount;
  }
  return { cost, paid, jobs, done };
}

function left(cost: number, budget: number): string {
  return cost > budget
    ? `${euros(cost - budget)} more than you have`
    : `${euros(budget - cost)} to spare`;
}

function closedText(count: number): string {
  return count === 1
    ? "One closed room is not in these sums."
    : `${count} closed rooms are not in these sums.`;
}

function progress(look: Look): string {
  if (look.closed) return "Closed";
  if (look.jobCount === 0) return "No jobs yet";
  return `${look.doneCount} of ${look.jobCount} done`;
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
  const { fromHome } = s;
  const rooms = s.strips.filter((strip) => !strip.out);
  const looks = rooms.map((strip) =>
    lookOf(
      strip,
      s.pages.find((page) => page.strip === strip)?.room,
      s.ideas,
    )
  );
  const sums = addUp(looks);
  const closed = looks.filter((look) => look.closed).length;
  const shown = rooms.find((strip) => strip === s.open) ?? rooms.at(0);
  const room = s.pages.find((page) => page.strip === shown)?.room;
  const turn = turnTo(s);
  const start = startPage(s);
  const out = leaveOut(s);
  const bring = bringRoom(s);
  return {
    strips: s.strips,
    pages: s.pages,
    sums,
    closed,
    startPage: start,
    addRoom: addRoom(s),
    bringRoom: bring,
    leaveOut: out,
    setBudget: setBudget(s),
    [TITLE]: s.title,
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#3d4f63", dark: "#b9c8d8" } }}>
        <div style={`${section};gap:1.5rem;padding:1.5rem 0 3rem`}>
          <header style="display:flex;flex-wrap:wrap;align-items:center;justify-content:space-between;gap:1rem 2rem">
            <div style="flex:1 1 16rem;min-width:0">
              <h1 style="margin:0;font-size:1.25rem;font-weight:600">
                {s.title}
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
              {closed > 0 && <p style={quiet}>{closedText(closed)}</p>}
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
                  onClick={() => turn({ strip })}
                >
                  <span style="display:block;position:relative;width:100%;height:7rem;background-color:var(--cf-theme-color-surface)">
                    <span
                      style={paintStyle(
                        look.paint,
                        percent(look.doneCount, look.jobCount),
                      )}
                    />
                  </span>
                  <span style="display:grid;grid-template-columns:minmax(0, 1fr);gap:0.125rem;box-sizing:border-box;width:100%;padding:0.5rem">
                    <strong style="overflow:hidden;text-overflow:ellipsis;white-space:nowrap">
                      {look.name}
                    </strong>
                    <span>{look.closed ? "–" : euros(look.cost)}</span>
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
                    onClick={() => start({ strip: shown })}
                  >
                    Start the page of this room
                  </cf-button>
                )}
              </section>
            )
            : isUnavailable(room.cost)
            ? (
              <p style={`${quiet};text-align:center`}>
                You cannot open this room, or somebody has removed its page.
              </p>
            )
            : <div style="contain:paint">{room}</div>}

          {shown !== undefined && (
            <div style="display:flex;flex-wrap:wrap;align-items:center;justify-content:center;gap:1rem">
              {room !== undefined && !isUnavailable(room.cost) && (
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
              {/* What was chosen at home may be no room. Then it has no cost. */}
              {fromHome !== undefined && !isUnavailable(fromHome.cost) &&
                !s.pages.some((page) => page.room === fromHome) && (
                <cf-button
                  variant="outline"
                  onClick={() => bring({ room: fromHome })}
                >
                  Add the room I chose at home
                </cf-button>
              )}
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
