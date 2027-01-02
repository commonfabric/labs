/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * Neighbors lend each other tools. The page is a pegboard: a tool that hangs
 * there is free, and an empty outline shows who has it and until when.
 *
 * Practice for level 5. Uses what 09, 21 and 23 show. `actions.ts` has the
 * handlers, and `tools.ts` the days of a loan and the drawings.
 */

import {
  myRole,
  pattern,
  type PatternState,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

import { Join, join } from "../../join.tsx";
import { nameOf, type Person } from "../../people.ts";
import {
  add,
  borrow,
  bringBack,
  claim,
  remove,
  setDays,
  type State,
  takeHome,
} from "./actions.ts";
import { daysLeft, dueText, holes, outline, turnText } from "./tools.ts";
import {
  board,
  buttons,
  column,
  daysStyle,
  dueStyle,
  heading,
  loanText,
  ownRow,
  quiet,
  spread,
  wall,
  wrap,
} from "./styles.ts";

/** The name of somebody, or an empty text for nobody. */
function nameIfAny(person: Person | undefined): string {
  return person === undefined ? "" : nameOf(person);
}

function namesOf(people: Person[]): string {
  return people.map((p) => nameOf(p)).join(", ");
}

export default pattern((s: PatternState<State>, { viewer, utcDay }) => {
  const role = myRole();
  const canWrite = role === "owner" || role === "writer";
  // Somebody who can only read now may have joined before. They get no controls.
  const joined = canWrite && s.people.some((p) => p.principal === viewer);

  // The day changes at midnight in Greenwich, which is in the afternoon in
  // California.
  const all = s.tools.map((tool) => {
    const line = s.loans.filter((l) => l.tool === tool);
    const loan = line.find((l) => l.since !== undefined);
    const waiting = line.filter((l) => l.since === undefined);
    const ownership = s.owners.find((o) => o.tool === tool);
    const left = loan === undefined
      ? 0
      : daysLeft(loan.since ?? utcDay, tool.days, utcDay);
    // -1 for somebody who does not wait.
    const ahead = waiting.findIndex((l) => l.by === viewer);
    return {
      tool,
      loan,
      left,
      holder: loan === undefined
        ? undefined
        : s.people.find((p) => p.principal === loan.by),
      holding: loan !== undefined && loan.by === viewer,
      owner: ownership === undefined
        ? undefined
        : s.people.find((p) => p.principal === ownership.by),
      own: ownership !== undefined && ownership.by === viewer,
      waiting: waiting.flatMap((l) =>
        s.people.filter((p) => p.principal === l.by)
      ),
      place: waiting.find((l) => l.by === viewer),
      ahead,
      turn: loan === undefined || ahead < 0
        ? ""
        : turnText(left, ahead, tool.days),
    };
  });
  const shown = all.filter((t) => !t.tool.home || t.loan !== undefined);
  const free = shown.filter((t) =>
    t.loan === undefined && t.waiting.length === 0
  );
  const borrowed = all.filter((t) => t.holding)
    .toSorted((a, b) => a.left - b.left);
  const first = borrowed.at(0);

  const joinHere = join(s);
  const take = borrow(s);
  const back = bringBack(s);
  const addTool = add(s);
  const own = claim(s);
  const keep = takeHome(s);
  const lendFor = setDays(s);
  const forget = remove(s);

  return {
    tools: all.map((t) => ({
      tool: t.tool,
      left: t.left,
      holder: nameIfAny(t.holder),
      owner: nameIfAny(t.owner),
      waiting: namesOf(t.waiting),
      ahead: t.ahead,
      turn: t.turn,
    })),
    loans: s.loans,
    shown: shown.map((t) => t.tool.name),
    join: joinHere,
    borrow: take,
    bringBack: back,
    add: addTool,
    claim: own,
    takeHome: keep,
    setDays: lendFor,
    remove: forget,
    [TITLE]: "Tool library",
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#b3261e", dark: "#ffb3a8" } }}>
        <div style="display:grid;grid-template-columns:minmax(0, 1fr);gap:1.5rem;box-sizing:border-box;width:100%;max-width:46rem;margin:0 auto;padding:1.5rem 1rem 3rem">
          <header>
            <h1 style="margin:0;font-size:1.75rem">The shed of our street</h1>
            <p role="status" style={`margin:0.25rem 0 0;${wrap}`}>
              {first === undefined
                ? `${free.length} of ${shown.length} tools are free`
                : `You have: ${first.tool.name}, ${dueText(first.left)}`}
            </p>
          </header>

          {!canWrite && (
            <p style={`margin:0;${quiet}`}>You can look, but not borrow.</p>
          )}
          <Join
            why="Join to borrow and lend. The neighbors see your name."
            people={s.people}
            profile={s.profile}
            join={joinHere}
          />

          <section aria-label="Tools" style={wall}>
            {shown.map((t) => {
              // A button takes only values that everybody here may read, so
              // they come before the names, which can be private.
              const borrowLabel = `Borrow: ${t.tool.name}`;
              const haveLabel = `I have it now: ${t.tool.name}`;
              const lineLabel = `Get in line: ${t.tool.name}`;
              const backLabel = `It is back: ${t.tool.name}`;
              const leaveLabel = `Leave the line: ${t.tool.name}`;
              const atHome = t.tool.home;
              const loan = t.loan;
              const place = t.place;
              const isFree = loan === undefined && t.waiting.length === 0;
              return (
                <div style={board}>
                  <div style="display:flex;justify-content:center;color:var(--cf-theme-color-primary)">
                    <svg viewBox="0 0 120 100" width="100%">
                      <path
                        d={holes()}
                        stroke="currentColor"
                        stroke-width="2.5"
                        stroke-linecap="round"
                        opacity={0.25}
                      />
                      <path
                        d={outline(t.tool.kind)}
                        fill={loan === undefined ? "currentColor" : "none"}
                        stroke="currentColor"
                        stroke-width="1.5"
                        stroke-linejoin="round"
                      />
                    </svg>
                  </div>
                  <strong style={wrap}>{t.tool.name}</strong>
                  <span style={`${quiet};${wrap}`}>
                    {t.owner === undefined
                      ? "From the shed"
                      : `Belongs to ${nameIfAny(t.owner)}`}
                  </span>
                  <div style={loanText}>
                    <span style={wrap}>
                      {loan !== undefined
                        ? `${
                          t.holding ? "You have" : `${nameIfAny(t.holder)} has`
                        } it`
                        : !isFree
                        ? "Back in the shed"
                        : t.tool.days === 1
                        ? "Free for 1 day"
                        : `Free for ${t.tool.days} days`}
                    </span>
                    {loan !== undefined && (
                      <span style={dueStyle(t.left < 0)}>
                        {dueText(t.left)}
                      </span>
                    )}
                    {t.waiting.length > 0 && (
                      <span style={`${quiet};${wrap}`}>
                        Next: {namesOf(t.waiting)}
                      </span>
                    )}
                    {t.turn !== "" && <span style={wrap}>{t.turn}</span>}
                    {atHome && (
                      <span style={wrap}>
                        Goes home to {nameIfAny(t.owner)} after that
                      </span>
                    )}
                  </div>
                  {joined && (
                    <div style={buttons}>
                      <div>
                        {isFree && !t.own && (
                          <cf-button
                            color="primary"
                            aria-label={borrowLabel}
                            onClick={() => take({ tool: t.tool })}
                          >
                            Borrow
                          </cf-button>
                        )}
                        {loan === undefined && t.ahead === 0 && (
                          <cf-button
                            color="primary"
                            aria-label={haveLabel}
                            onClick={() => take({ tool: t.tool })}
                          >
                            I have it now
                          </cf-button>
                        )}
                        {!t.holding && !t.own && !atHome &&
                          place === undefined && !isFree && (
                          <cf-button
                            variant="outline"
                            aria-label={lineLabel}
                            onClick={() => take({ tool: t.tool })}
                          >
                            Get in line
                          </cf-button>
                        )}
                      </div>
                      <div>
                        {loan !== undefined && (t.holding || t.own) && (
                          <cf-button
                            variant="outline"
                            aria-label={backLabel}
                            onClick={() =>
                              back({ loan })}
                          >
                            It is back
                          </cf-button>
                        )}
                        {place !== undefined &&
                          (loan === undefined || !t.own) && (
                          <cf-button
                            variant="ghost"
                            aria-label={leaveLabel}
                            onClick={() => back({ loan: place })}
                          >
                            Leave the line
                          </cf-button>
                        )}
                      </div>
                    </div>
                  )}
                </div>
              );
            })}
          </section>

          {joined && (
            <section aria-label="Your tools" style={column}>
              <h2 style={heading}>Your tools</h2>
              {all.filter((t) => t.own).map((t) => (
                <div style={ownRow}>
                  <div style={spread}>
                    <strong style={wrap}>{t.tool.name}</strong>
                    <label style="display:flex;align-items:center;gap:0.5rem">
                      Days
                      <input
                        aria-label={`Days: ${t.tool.name}`}
                        type="number"
                        style={daysStyle}
                        value={String(t.tool.days)}
                        onChange={(e) =>
                          lendFor({ tool: t.tool, days: e.value })}
                      />
                    </label>
                  </div>
                  <div style={spread}>
                    <div style="display:flex;gap:0.5rem">
                      {!t.tool.home && (
                        <cf-button
                          variant="ghost"
                          aria-label={`Not mine: ${t.tool.name}`}
                          onClick={() => own({ tool: t.tool, mine: false })}
                        >
                          Leave it to the shed
                        </cf-button>
                      )}
                      {t.tool.home && (
                        <cf-button
                          variant="outline"
                          aria-label={`Lend again: ${t.tool.name}`}
                          onClick={() => keep({ tool: t.tool, home: false })}
                        >
                          Lend it again
                        </cf-button>
                      )}
                      {t.tool.home && t.loan === undefined && (
                        <cf-button
                          variant="ghost"
                          aria-label={`Remove: ${t.tool.name}`}
                          onClick={() => forget({ tool: t.tool })}
                        >
                          Remove
                        </cf-button>
                      )}
                    </div>
                    {!t.tool.home && (
                      <cf-button
                        variant="outline"
                        aria-label={`Take home: ${t.tool.name}`}
                        onClick={() => keep({ tool: t.tool, home: true })}
                      >
                        Take it home
                      </cf-button>
                    )}
                  </div>
                </div>
              ))}
              <cf-message-input
                aria-label="Another tool"
                placeholder="A tool that you can lend"
                buttonText="Hang it up"
                oncf-send={(e) => addTool({ name: e.message })}
              />
              <details>
                <summary>Is something in the shed yours?</summary>
                <div style="display:flex;flex-wrap:wrap;gap:0.5rem;padding:0.75rem 0">
                  {all.filter((t) => t.owner === undefined).map((t) => (
                    <button
                      type="button"
                      aria-label={`Mine: ${t.tool.name}`}
                      style="max-width:100%;padding:0.5rem 0.875rem;border:1px solid var(--cf-theme-color-border);border-radius:0.25rem;background:transparent;color:inherit;font-family:inherit;font-size:1rem;text-align:left;overflow-wrap:anywhere"
                      onClick={() => own({ tool: t.tool, mine: true })}
                    >
                      {t.tool.name}
                    </button>
                  ))}
                </div>
              </details>
            </section>
          )}
        </div>
      </cf-theme>
    ),
  };
});
