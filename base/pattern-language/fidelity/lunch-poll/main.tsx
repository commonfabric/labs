// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Hosts a shared daily ballot and meal history on the compiled row runtime. */

// deno-lint-ignore cf-package/no-self-import -- Exercise the public authoring entry point.
import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";

import {
  addOption,
  cast,
  claimHost,
  clear,
  clearVisits,
  join,
  logVisit,
  type PollInput,
  removeOption,
  removeVisit,
  reset,
  saveImage,
  selectedProfile,
  setOptionDraft,
  setVisitDate,
  setVisitTitle,
} from "./ballot.ts";
import { IdentityCard } from "./identity-card.tsx";
import {
  calendar,
  dish,
  displayName,
  initials,
  percent,
  share,
  voteButton,
} from "./presentation.ts";

/** Renders member controls in option order and a separate shared ranking. */
export const LunchPoll = pattern(
  (state: PatternState<PollInput>, { viewer, utcDay }) => {
    const {
      question,
      people,
      options,
      votes,
      host,
      profile,
      visits,
      optionDraft,
    } = state;
    const own = selectedProfile(profile, viewer);
    const joined = own !== undefined &&
      people.some((person) => person.principal === viewer);
    const isHost = own !== undefined && host?.principal === viewer;
    const today = votes.filter((vote) => vote.mark.day === utcDay);
    const tallies = options.map((option) => {
      const marks = today.filter((vote) => vote.option === option);
      return {
        option,
        marks,
        red: marks.filter((vote) => vote.mark.color === "red").length,
        yellow: marks.filter((vote) => vote.mark.color === "yellow").length,
        green: marks.filter((vote) => vote.mark.color === "green").length,
      };
    });
    const ranked = tallies.toSorted((a, b) =>
      (a.red - b.red) || (b.green - a.green)
    );
    const winner = today.length === 0 ? undefined : ranked.at(0);
    const recent = visits.toSorted((a, b) =>
      a.date === b.date ? b.loggedAt - a.loggedAt : a.date < b.date ? 1 : -1
    ).slice(
      0,
      8,
    );
    const places = visits.filter((v) =>
      visits.find((other) => other.title === v.title) === v
    ).map((place) => {
      const meals = visits.filter((v) => v.title === place.title);
      // One character per matching mark lets length count across snapshots.
      const green = meals.map((meal) =>
        meal.votes.filter((v) =>
          v.option === place.title && v.color === "green"
        )
          .map((_) =>
            "x"
          ).join("")
      ).join("").length;
      const red = meals.map((meal) =>
        meal.votes.filter((v) =>
          v.option === place.title && v.color === "red"
        )
          .map((_) => "x").join("")
      ).join("").length;
      const yellow = meals.map((meal) =>
        meal.votes.filter((v) =>
          v.option === place.title && v.color === "yellow"
        )
          .map((_) =>
            "x"
          ).join("")
      ).join("").length;
      return { title: place.title, count: meals.length, green, yellow, red };
    }).toSorted((a, b) => (b.count - a.count) || (b.green - a.green)).slice(
      0,
      5,
    );
    const castHere = cast(state);
    const joinHere = join(state);
    const claimHere = claimHost(state);
    const clearHere = clear(state);
    const submission = { value: optionDraft };
    const addHere = addOption(state);
    const removeHere = removeOption(state);
    const logHere = logVisit(state);
    const resetHere = reset(state);
    const deleteHere = removeVisit(state);
    const clearHistoryHere = clearVisits(state);
    const myName = displayName(own === undefined ? "" : own.name);
    const hostName = displayName(host === undefined ? "" : host.joinedName);

    return {
      people,
      recent,
      places,
      options,
      today,
      votes,
      tallies,
      ranked,
      winner,
      joined,
      isHost,
      visits,
      join: joinHere,
      claimHost: claimHere,
      cast: castHere,
      clear: clearHere,
      addOption: addHere,
      saveImage: saveImage(state),
      removeOption: removeHere,
      reset: resetHere,
      logVisit: logHere,
      removeVisit: deleteHere,
      clearVisits: clearHistoryHere,
      [UI]: (
        <section style='--paper:#f1f5ef;--ink:#1d3629;background-color:var(--paper);color:var(--ink);min-height:100vh;font-family:"Avenir Next", system-ui, -apple-system, sans-serif;font-size:14px;overflow-wrap:anywhere'>
          <header style="background-color:white;padding:20px 16px 16px;border-bottom:1px solid #d9e5dc;box-shadow:0 2px 8px rgba(27,59,40,0.05)">
            <div style="max-width:720px;margin:0 auto">
              <div style="display:flex;gap:12px;justify-content:space-between;align-items:center">
                <div style="display:flex;align-items:center;gap:12px">
                  <span role="presentation" style="display:flex;flex-shrink:0">
                    <svg width="44" height="44" viewBox="0 0 44 44">
                      <rect width="44" height="44" rx="14" fill="#20573f" />
                      <circle cx="27" cy="14" r="6" fill="#f7bf54" />
                      <path
                        d="M8 22H36C35 29 30 33 22 33C14 33 9 29 8 22Z"
                        fill="#fffaf0"
                      />
                      <path
                        d="M16 34H28V36H16ZM10 18L6 10L8 9L12 18ZM15 18L13 8L15 8L17 18Z"
                        fill="#fffaf0"
                      />
                    </svg>
                  </span>
                  <h2 style="font-size:23px;font-weight:700;margin:0;line-height:1.2">
                    {question}
                  </h2>
                </div>
                {isHost && (
                  <span style="white-space:nowrap;border:1px solid #93c5fd;border-radius:9999px;padding:4px 10px;background-color:#dbeafe;font-size:11px;font-weight:700;letter-spacing:0.05em;color:#1e40af">
                    HOST
                  </span>
                )}
              </div>
              <div style="margin-top:12px;color:#53645a;font-size:13px">
                <strong style="color:#374151">
                  {joined ? calendar(utcDay) : "Today"} UTC
                </strong>{" "}
                · {people.length} joined · {options.length}{" "}
                {options.length === 1 ? "option" : "options"} · {today.length}
                {" "}
                {today.length === 1 ? "vote today" : "votes today"}
                {joined && !isHost && (
                  <span style="margin-left:4px">· hosted by {hostName}</span>
                )}
              </div>
              <div style="display:flex;flex-wrap:wrap;gap:6px;margin-top:12px">
                {people.map((person) => (
                  <IdentityCard
                    name={person.joinedName}
                    self={person.principal === viewer}
                  />
                ))}
              </div>
            </div>
          </header>
          <div style="width:calc(100% - 32px);padding:16px 0;max-width:720px;margin:0 auto">
            {!joined && (
              <div style="padding:16px;margin-bottom:16px;border:1px solid #fde68a;background-color:#fef3c7;border-radius:8px">
                <div style="font-size:12px;font-weight:700;letter-spacing:0.05em;color:#92400e;margin-bottom:8px">
                  JOIN THE POLL
                </div>
                <div style="font-size:13px;color:#78350f;margin-bottom:12px">
                  {hostName === ""
                    ? "First to join becomes the host."
                    : "Hosted by " + hostName + "."}
                </div>
                {myName.trim() === ""
                  ? (
                    <span>
                      Set a display name in your home profile to join the poll.
                    </span>
                  )
                  : (
                    <button
                      type="button"
                      aria-label="Join the poll with your profile"
                      style="cursor:pointer;font-family:inherit;border:0;border-radius:8px;padding:9px 16px;font-weight:600;background-color:#2f6f4e;color:white"
                      onClick={joinHere}
                    >
                      Join as {myName}
                    </button>
                  )}
              </div>
            )}
            {joined && !isHost && (
              <button
                type="button"
                style="cursor:pointer;font-family:inherit;margin-bottom:12px;color:#2f6f4e;border:0;background-color:transparent;font-weight:600"
                onClick={claimHere}
              >
                Take over hosting
              </button>
            )}
            {winner !== undefined && (
              <div style="padding:16px;margin-bottom:16px;border:2px solid #10b981;border-radius:8px;background-color:#ecfdf5">
                <div style="display:flex;align-items:center;gap:8px;margin-bottom:6px;font-size:12px;font-weight:700;letter-spacing:0.05em;color:#065f46">
                  <span style="font-size:22px">🏆</span>TOP CHOICE
                </div>
                <div style="font-size:20px;font-weight:700;color:#064e3b;margin-bottom:4px">
                  {winner.option.title}
                </div>
                <div style="font-size:13px;color:#047857">
                  {winner.green} love it · {winner.yellow} okay with it
                  {winner.red > 0 && (
                    <span style="color:#b91c1c">
                      · {winner.red} can't accept
                    </span>
                  )}
                </div>
              </div>
            )}
            {options.length === 0
              ? (
                <div style="padding:32px 20px;border:1px dashed #d1d5db;border-radius:8px;text-align:center;color:#6b7280">
                  <div style="font-size:32px;margin-bottom:8px">🍽️</div>
                  <strong>No options yet</strong>
                  <div style="font-size:13px;margin-top:4px">
                    {isHost
                      ? "Add the first one below."
                      : hostName === ""
                      ? "Waiting for a host to join."
                      : hostName + " can add the first option."}
                  </div>
                </div>
              )
              : (
                <div style="margin-bottom:16px;padding:12px 16px;background-color:#f9fafb;border:1px solid #e5e7eb;border-radius:8px">
                  <div style="font-size:11px;font-weight:700;letter-spacing:0.05em;color:#6b7280;margin-bottom:10px">
                    ALL OPTIONS
                  </div>
                  {ranked.map(({ option, marks, green, yellow, red }) => {
                    const total = marks.length;

                    const love = marks.filter((v) => v.mark.color === "green");
                    const okay = marks.filter((v) => v.mark.color === "yellow");
                    const veto = marks.filter((v) => v.mark.color === "red");
                    return (
                      <div style="margin-top:8px;padding:8px 12px;background-color:white;border:1px solid #dfe8e1;border-radius:10px">
                        <div style="display:flex;align-items:center;justify-content:space-between;gap:8px;font-size:13px;color:#111827">
                          <strong>{option.title}</strong>
                          <span>{total} {total === 1 ? "vote" : "votes"}</span>
                        </div>
                        <div style="display:flex;flex-wrap:wrap;gap:5px;margin-top:6px;font-size:11px;font-weight:600">
                          {green > 0 && (
                            <span
                              style="padding:4px 8px;border-radius:9999px;background-color:#e4f4eb;color:#1c6647"
                              title={love.map((v) => v.voter.joinedName).join(
                                ", ",
                              )}
                            >
                              Love · {love.map((v) =>
                                initials(v.voter.joinedName)
                              )
                                .join(" · ")} · {green}{" "}
                              ({percent(green, total)}%)
                            </span>
                          )}
                          {yellow > 0 && (
                            <span
                              style="padding:4px 8px;border-radius:9999px;background-color:#fff2cd;color:#785509"
                              title={okay.map((v) => v.voter.joinedName).join(
                                ", ",
                              )}
                            >
                              Okay ·{" "}
                              {okay.map((v) => initials(v.voter.joinedName))
                                .join(" · ")} · {yellow}{" "}
                              ({percent(yellow, total)}%)
                            </span>
                          )}
                          {red > 0 && (
                            <span
                              style="padding:4px 8px;border-radius:9999px;background-color:#fce7e4;color:#932f2a"
                              title={veto.map((v) => v.voter.joinedName).join(
                                ", ",
                              )}
                            >
                              Veto · {veto.map((v) =>
                                initials(v.voter.joinedName)
                              )
                                .join(" · ")} · {red} ({percent(red, total)}%)
                            </span>
                          )}
                        </div>
                        {
                          /* Only the width changes. Each flex item inherits it through a
                            boxless parent so its transition stays in the static template. */
                        }
                        <div
                          role="img"
                          aria-label={"Vote distribution for " + option.title}
                          style="display:flex;height:8px;border-radius:4px;overflow:hidden;background-color:#e5ebe6;margin:8px 0 4px"
                        >
                          <span
                            style={{
                              display: "contents",
                              width: share(green, total),
                            }}
                          >
                            <span style="width:inherit;transition:width 240ms ease-out;background-color:#2f8a64" />
                          </span>
                          <span
                            style={{
                              display: "contents",
                              width: share(yellow, total),
                            }}
                          >
                            <span style="width:inherit;transition:width 240ms ease-out;background-color:#d4a82f" />
                          </span>
                          <span
                            style={{
                              display: "contents",
                              width: share(red, total),
                            }}
                          >
                            <span style="width:inherit;transition:width 240ms ease-out;background-color:#a33b35" />
                          </span>
                        </div>
                      </div>
                    );
                  })}
                </div>
              )}
            {tallies.map(({ option, marks, red, green }) => {
              const rank = 1 + tallies.filter((t) =>
                t.red < red ||
                (t.red === red &&
                  (t.green > green ||
                    (t.green === green && t.option.position < option.position)))
              ).length;
              const mine = marks.find((v) => v.voter.principal === viewer);
              const greenSelected = mine !== undefined &&
                mine.mark.color === "green";
              const yellowSelected = mine !== undefined &&
                mine.mark.color === "yellow";
              const redSelected = mine !== undefined &&
                mine.mark.color === "red";
              return (
                <article
                  title={option.title}
                  style="margin-bottom:12px;padding:12px;border:1px solid #dce6de;border-radius:14px;background-color:white;box-shadow:0 3px 10px rgba(35,65,42,0.07);display:flex;flex-wrap:wrap;align-items:center;gap:10px"
                >
                  <div style="min-width:56px;width:18%;max-width:96px;aspect-ratio:1;border-radius:12px;overflow:hidden;background-color:#fbf6ea;border:1px solid #f2e8ce;display:flex;align-items:center;justify-content:center;font-size:34px">
                    {option.imageUrl !== undefined
                      ? (
                        <img
                          alt=""
                          src={option.imageUrl}
                          style="width:100%;height:100%;object-fit:cover"
                        />
                      )
                      : <span>{dish(option.title)}</span>}
                  </div>
                  <span style="min-width:28px;height:28px;display:inline-flex;align-items:center;justify-content:center;border-radius:9999px;background-color:#f3f4f6;color:#374151;font-size:12px;font-weight:700">
                    #{rank}
                  </span>
                  <div style="flex:1 1 150px;min-width:0">
                    <div style="font-weight:700;font-size:16px;color:#1d3629">
                      {option.title}
                    </div>
                    <div style="font-size:12px;color:#52625a;margin-top:4px">
                      added by {displayName(option.addedByName)}
                      {isHost && (
                        <span>
                          <button
                            type="button"
                            aria-label="Log that we went here (host)"
                            style="cursor:pointer;font-family:inherit;margin-left:6px;background-color:#eaf6ef;border:1px solid #b7e0c8;border-radius:9999px;padding:2px 10px;color:#2f6f4e;font-size:11px;font-weight:600"
                            onClick={() =>
                              logHere({ title: option.title, date: "" })}
                          >
                            ✓ we went here
                          </button>
                        </span>
                      )}
                    </div>
                    {isHost && (
                      <details style="font-size:11px;margin-top:4px;color:#6b7280">
                        <summary
                          aria-label="Remove option (host)"
                          style="cursor:pointer;font-family:inherit;text-decoration:underline"
                        >
                          remove
                        </summary>
                        <div style="margin-top:8px;padding:8px 10px;background-color:#fef2f2;border:1px solid #fecaca;border-radius:6px;font-size:12px;color:#991b1b">
                          Remove "{option.title}" and discard its votes?
                          <button
                            type="button"
                            style="cursor:pointer;font-family:inherit;background-color:#a33b35;color:white;border:0;border-radius:6px;padding:5px"
                            onClick={() => removeHere({ option })}
                          >
                            Yes, remove
                          </button>
                        </div>
                      </details>
                    )}
                  </div>
                  {joined && (
                    <div style="display:flex;flex:1 0 148px;justify-content:flex-end;gap:8px;align-items:center">
                      <button
                        type="button"
                        aria-label={greenSelected
                          ? "Clear my green vote"
                          : "Love it"}
                        aria-pressed={greenSelected}
                        style="cursor:pointer;font-family:inherit;width:44px;height:44px;font-size:17px;border-radius:12px;padding:0;border:0;background-color:white"
                        onClick={() => castHere({ option, color: "green" })}
                      >
                        <span style={voteButton(greenSelected, "green")}>
                          🟢
                        </span>
                      </button>
                      <button
                        type="button"
                        aria-label={yellowSelected
                          ? "Clear my yellow vote"
                          : "Okay with it"}
                        aria-pressed={yellowSelected}
                        style="cursor:pointer;font-family:inherit;width:44px;height:44px;font-size:17px;border-radius:12px;padding:0;border:0;background-color:white"
                        onClick={() => castHere({ option, color: "yellow" })}
                      >
                        <span style={voteButton(yellowSelected, "yellow")}>
                          🟡
                        </span>
                      </button>
                      <button
                        type="button"
                        aria-label={redSelected ? "Clear my red vote" : "Veto"}
                        aria-pressed={redSelected}
                        style="cursor:pointer;font-family:inherit;width:44px;height:44px;font-size:17px;border-radius:12px;padding:0;border:0;background-color:white"
                        onClick={() => castHere({ option, color: "red" })}
                      >
                        <span style={voteButton(redSelected, "red")}>🔴</span>
                      </button>
                    </div>
                  )}
                </article>
              );
            })}
            {visits.length > 0 && (
              <div>
                <div style="margin-bottom:16px;padding:12px 16px;background-color:#fdf6ec;border:1px solid #f0e0c8;border-radius:8px">
                  <div style="display:flex;justify-content:space-between;align-items:center;font-size:11px;font-weight:700;letter-spacing:0.05em;color:#92702a;margin-bottom:10px">
                    🗓 RECENTLY EATEN
                    {isHost && (
                      <details>
                        <summary
                          aria-label="Clear all history (host)"
                          style="cursor:pointer;font-family:inherit;text-decoration:underline;font-weight:400"
                        >
                          clear all
                        </summary>
                        <button
                          type="button"
                          style="cursor:pointer;font-family:inherit;background-color:#a33b35;color:white;border:0;border-radius:6px;padding:5px"
                          onClick={clearHistoryHere}
                        >
                          Clear all
                        </button>
                      </details>
                    )}
                  </div>
                  {recent.map((visit) => (
                    <div style="display:flex;justify-content:space-between;align-items:baseline;gap:8px;padding:4px 0;font-size:13px;color:#5b4a2c">
                      <span>{visit.title}</span>
                      <span style="font-size:12px;color:#92702a">
                        {visit.date}
                        {isHost && (
                          <button
                            type="button"
                            aria-label="Delete this visit (host)"
                            style="cursor:pointer;font-family:inherit;border:0;background-color:transparent;color:#92702a"
                            onClick={() => deleteHere({ visit })}
                          >
                            ✕
                          </button>
                        )}
                      </span>
                    </div>
                  ))}
                </div>
                <div style="margin-bottom:16px;padding:12px 16px;background-color:#f3f0fb;border:1px solid #ddd2f0;border-radius:8px">
                  <div style="font-size:11px;font-weight:700;letter-spacing:0.05em;color:#5b3fa3;margin-bottom:10px">
                    📊 LUNCH STATS
                  </div>
                  {places.map((place) => (
                    <div style="display:flex;justify-content:space-between;align-items:baseline;gap:8px;padding:4px 0;font-size:13px;color:#473266">
                      <span>{place.title}</span>
                      <span style="font-size:12px">
                        {place.count}×　🟢 {place.green}🟡 {place.yellow}🔴{" "}
                        {place.red}
                      </span>
                    </div>
                  ))}
                </div>
              </div>
            )}
            {isHost && (
              <div style="margin-top:16px;margin-bottom:16px;padding:12px 16px;background-color:#eff6ff;border:1px solid #bfdbfe;border-radius:8px">
                <div style="font-size:11px;font-weight:700;letter-spacing:0.05em;color:#1e40af;margin-bottom:8px">
                  HOST CONTROLS
                </div>
                <div style="display:flex;flex-wrap:wrap;align-items:center;gap:8px">
                  <cf-input
                    timingStrategy="immediate"
                    aria-label="Option title"
                    placeholder="Add an option…"
                    value={optionDraft}
                    oncf-input={setOptionDraft(state)}
                    oncf-submit={addHere}
                  />
                  <button
                    type="button"
                    style="cursor:pointer;font-family:inherit;background-color:#2f6f4e;color:white;border:0;border-radius:8px;padding:9px 16px;font-weight:600"
                    onClick={() => addHere({ detail: submission })}
                  >
                    Add
                  </button>
                  {votes.length > 0 && (
                    <details>
                      <summary style="cursor:pointer;font-family:inherit;background-color:white;color:#1e40af;border:1px solid #bfdbfe;border-radius:8px;padding:8px">
                        Reset votes
                      </summary>
                      <button
                        type="button"
                        style="cursor:pointer;font-family:inherit;background-color:#a33b35;color:white;border:0;border-radius:8px;padding:8px;margin-top:6px"
                        onClick={resetHere}
                      >
                        Yes, reset
                      </button>
                    </details>
                  )}
                </div>
                <div style="display:flex;flex-wrap:wrap;align-items:center;gap:8px;margin-top:8px">
                  <cf-input
                    aria-label="Visited place"
                    placeholder="Where did you eat?"
                    value={state.visitTitle}
                    oncf-input={setVisitTitle(state)}
                  />
                  <cf-input
                    type="date"
                    aria-label="Visit date"
                    value={state.visitDate}
                    oncf-input={setVisitDate(state)}
                  />
                  <button
                    type="button"
                    style="cursor:pointer;font-family:inherit;background-color:white;color:#1e40af;border-radius:8px;padding:8px;border:0"
                    onClick={() =>
                      logHere({
                        title: state.visitTitle,
                        date: state.visitDate,
                      })}
                  >
                    Log visit
                  </button>
                </div>
              </div>
            )}
          </div>
        </section>
      ),
    };
  },
);
