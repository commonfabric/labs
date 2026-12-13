// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Lunch Poll's shared ballot, roster, host controls, and visit history. */

import {
  type AuthoredByCurrentUser,
  type Confidential,
  type CurrentPrincipal,
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSession,
  type PerSpace,
  type PerUser,
  type Principal,
  type RepresentsCurrentUser,
  type RequiresIntegrity,
  type Statement,
  UI,
  type Verb,
  type WriteAuthorizedBy,
} from "@commonfabric/pattern-language";

type Color = "green" | "yellow" | "red";
type Private<T> = Confidential<
  T,
  readonly [{
    type: "https://commonfabric.org/cfc/atom/User";
    subject: CurrentPrincipal;
  }]
>;
type SelectedProfile = RequiresIntegrity<
  Profile,
  readonly [{
    kind: "represents-principal";
    subject: CurrentPrincipal;
  }]
>;

interface Profile {
  principal: Principal;
  name?: string;
}

interface Participant extends Statement {
  profile: RepresentsCurrentUser<Profile>;
  joinedName: string;
}

interface Option {
  title: string;
  addedBy: Principal;
  imageUrl?: string;
}

interface Vote {
  voter: WriteAuthorizedBy<Profile, typeof cast>;
  option: WriteAuthorizedBy<Option, typeof cast>;
  mark: WriteAuthorizedBy<
    AuthoredByCurrentUser<{ color: Color; at: number; day: number }>,
    typeof cast
  >;
}

interface Visit {
  title: string;
  loggedBy: Principal;
  loggedAt: number;
  votes: { voter: Profile; name: string; option: string; color: Color }[];
}

interface Poll {
  question: Default<string, "Where should we eat?">;
  profile?: PerUser<SelectedProfile>;
  host?: PerSpace<Profile>;
  people: PerSpace<WriteAuthorizedBy<Default<Participant[], []>, typeof join>>;
  options: PerSpace<Default<Option[], []>>;
  votes: PerSpace<Default<Vote[], []>>;
  visits: PerSpace<Default<Visit[], []>>;
  editing?: PerUser<Option>;
  optionDraft: PerSession<Private<Default<string, "">>>;
  confirmReset: PerSession<Private<Default<boolean, false>>>;
}

type Ballot = Pick<Poll, "profile" | "people" | "options" | "votes">;
type Administration = Pick<Poll, "profile" | "host">;

/** Resolves the bound profile for this principal. */
function selectedProfile(
  profile: Poll["profile"],
  principal: Principal,
): Profile | undefined {
  return profile !== undefined && profile.principal === principal
    ? profile
    : undefined;
}

/** Requires the actor's selected profile to be the current host. */
function requireHost(state: Administration, issuer: Principal): void {
  const profile = selectedProfile(state.profile, issuer);
  if (profile === undefined || state.host !== profile) {
    throw new Error("Only the host can change the poll.");
  }
}

const join: (state: Pick<Poll, "host" | "profile" | "people">) => Verb<void> =
  handler<void, Pick<Poll, "host" | "profile" | "people">>(
    (_, state, { issuer }) => {
      const profile = selectedProfile(state.profile, issuer);
      if (profile === undefined) {
        throw new Error("Your profile is unavailable.");
      }
      const name = (profile.name ?? "").trim();
      if (name === "") throw new Error("Set a display name to join.");
      if (state.people.some((person) => person.profile === profile)) return;
      if (state.people.length === 0) state.host = profile;
      state.people.push({ profile, joinedName: name });
    },
  );

const claimHost = handler<void, Pick<Poll, "host" | "profile" | "people">>(
  (_, state, { issuer }) => {
    const profile = selectedProfile(state.profile, issuer);
    if (
      profile === undefined ||
      !state.people.some((person) => person.profile === profile)
    ) throw new Error("Join the poll to claim host.");
    state.host = profile;
  },
);

const cast: (state: Ballot) => Verb<{ option: Option; color: Color }> = handler<
  { option: Option; color: Color },
  Ballot
>(
  ({ option, color }, state, { issuer, time, utcDay }) => {
    const profile = selectedProfile(state.profile, issuer);
    if (
      profile === undefined ||
      !state.people.some((person) => person.profile === profile)
    ) throw new Error("Join the poll before voting.");
    if (!state.options.includes(option)) throw new Error("Option unavailable.");

    const previous = state.votes.find((vote) =>
      vote.option === option && vote.voter === profile
    );
    if (previous === undefined) {
      state.votes.push({
        option,
        voter: profile,
        mark: { color, at: time, day: utcDay },
      });
    } else if (previous.mark.color === color && previous.mark.day === utcDay) {
      state.votes.remove(previous);
    } else {
      previous.mark = { color, at: time, day: utcDay };
    }
  },
);

const clear = handler<{ option: Option }, Pick<Poll, "profile" | "votes">>(
  ({ option }, { profile, votes }, { issuer }) => {
    const own = selectedProfile(profile, issuer);
    if (own === undefined) throw new Error("Your profile is unavailable.");
    const vote = votes.find((row) =>
      row.option === option && row.voter === own
    );
    if (vote !== undefined) votes.remove(vote);
  },
);

const addOption = handler<
  { detail: { value: string } },
  Administration & Pick<Poll, "options" | "optionDraft">
>(
  ({ detail: { value } }, state, { issuer }) => {
    requireHost(state, issuer);
    const name = value.trim();
    if (name === "") throw new Error("Enter an option title.");
    if (state.options.some((row) => row.title === name)) {
      throw new Error("Option already listed.");
    }
    state.options.push({ title: name, addedBy: issuer });
    state.optionDraft = "";
  },
);

type Editor = Administration & Pick<Poll, "options" | "editing">;

const selectOption = handler<{ option: Option }, Editor>(
  ({ option }, state, { issuer }) => {
    requireHost(state, issuer);
    if (!state.options.includes(option)) throw new Error("Option unavailable.");
    state.editing = option;
  },
);

const cancelEdit = handler<void, Pick<Poll, "editing">>((_, state) => {
  state.editing = undefined;
});

const renameOption = handler<
  { detail: { value: string } },
  Editor
>(({ detail }, state, { issuer }) => {
  requireHost(state, issuer);
  const name = detail.value.trim();
  const option = state.editing;
  if (name === "" || option === undefined || !state.options.includes(option)) {
    throw new Error("Choose an option and enter a title.");
  }
  if (state.options.some((row) => row !== option && row.title === name)) {
    throw new Error("Option already listed.");
  }
  option.title = name;
  state.editing = undefined;
});

const setOptionDraft = handler<
  { detail: { value: string } },
  Pick<Poll, "optionDraft">
>(({ detail: { value } }, state) => {
  state.optionDraft = value;
});

const saveImage = handler<
  { option: Option; url: string },
  Administration & Pick<Poll, "options">
>(({ option, url }, state, { issuer }) => {
  requireHost(state, issuer);
  if (!state.options.includes(option)) throw new Error("Option unavailable.");
  const candidate = url.trim();
  if (
    !/^https?:\/\/[^/\s]+[^\s]*$/i.test(candidate) &&
    !/^data:image\/(png|jpeg|webp|gif|avif);base64,[a-z0-9+/]+=*$/i.test(
      candidate,
    )
  ) throw new Error("Image URL is unsupported.");
  option.imageUrl = candidate;
});

const removeOption = handler<
  { option: Option },
  Administration & Pick<Poll, "options" | "votes" | "editing">
>(({ option }, state, { issuer }) => {
  requireHost(state, issuer);
  if (!state.options.includes(option)) return;
  for (const vote of state.votes.filter((vote) => vote.option === option)) {
    state.votes.remove(vote);
  }
  if (state.editing === option) state.editing = undefined;
  state.options.remove(option);
});

/** Clears the full collection in a single host event. */
function resetBallot(state: PatternState<Pick<Poll, "votes">>): void {
  for (const vote of state.votes.slice()) state.votes.remove(vote);
}

const reset = handler<
  void,
  Administration & Pick<Poll, "votes" | "confirmReset">
>(
  (_, state, { issuer }) => {
    requireHost(state, issuer);
    resetBallot(state);
    state.confirmReset = false;
  },
);

type History =
  & Administration
  & Pick<Poll, "people" | "options" | "votes" | "visits">;

/** Freezes the ballot and names as they stood at the visit. */
function snapshot(
  state: PatternState<History>,
  utcDay: number,
): Visit["votes"] {
  return state.votes.filter((vote) =>
    vote.mark.day === utcDay && state.options.includes(vote.option)
  ).map((vote) => {
    const participant = state.people.find((row) => row.profile === vote.voter);
    return {
      voter: vote.voter,
      name: participant === undefined ? "" : participant.joinedName,
      option: vote.option.title,
      color: vote.mark.color,
    };
  });
}

/** Keeps the most recent two hundred visits. */
function trimHistory(state: PatternState<History>) {
  if (state.visits.length > 200) {
    const byDate = state.visits.toSorted((a, b) => b.loggedAt - a.loggedAt);
    for (const visit of byDate.slice(200)) state.visits.remove(visit);
    let previous: Visit | undefined = undefined;
    for (const visit of byDate.slice(0, 200)) {
      if (previous !== undefined) state.visits.moveAfter(visit, previous);
      previous = visit;
    }
  }
}

const logOption = handler<{ option: Option }, History>(
  ({ option }, state, { issuer, time, utcDay }) => {
    requireHost(state, issuer);
    if (!state.options.includes(option)) throw new Error("Option unavailable.");
    state.visits.push({
      title: option.title,
      loggedBy: issuer,
      loggedAt: time,
      votes: snapshot(state, utcDay),
    });
    trimHistory(state);
  },
);

const logVisit = handler<
  { option?: Option; title?: string },
  History
>(({ option, title }, state, { issuer, time, utcDay }) => {
  requireHost(state, issuer);
  const name = (title ?? "").trim();
  const listed = state.options.find((row) => row === option);
  const place = name || listed?.title || "";
  if (place === "") throw new Error("Name a place for this visit.");
  state.visits.push({
    title: place,
    loggedBy: issuer,
    loggedAt: time,
    votes: snapshot(state, utcDay),
  });
  trimHistory(state);
});

const removeVisit = handler<
  { visit: Visit },
  Administration & Pick<Poll, "visits">
>(({ visit }, state, { issuer }) => {
  requireHost(state, issuer);
  if (state.visits.includes(visit)) state.visits.remove(visit);
});

const clearVisits = handler<void, Administration & Pick<Poll, "visits">>(
  (_, state, { issuer }) => {
    requireHost(state, issuer);
    for (const visit of state.visits.slice()) state.visits.remove(visit);
  },
);

const confirmReset = handler<void, Pick<Poll, "confirmReset">>((_, state) => {
  state.confirmReset = !state.confirmReset;
});

/** Renders member controls in option order and a separate shared ranking. */
export const LunchPoll = pattern(
  (state: PatternState<Poll>, { viewer, utcDay }) => {
    const { question, people, options, votes, host, profile, visits } = state;
    const own = selectedProfile(profile, viewer);
    const joined = own !== undefined &&
      people.some((person) => person.profile === own);
    const isHost = own !== undefined && host === own;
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
    const castHere = cast(state);
    const joinHere = join(state);
    const claimHere = claimHost(state);
    const clearHere = clear(state);
    const addHere = addOption(state);
    const removeHere = removeOption(state);
    const logHere = logOption(state);
    const resetHere = reset(state);
    const edit = selectOption(state);
    const editing = state.editing;
    const forget = removeVisit(state);
    const colors: Color[] = ["green", "yellow", "red"];

    return {
      people,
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
      logVisit: logVisit(state),
      removeVisit: removeVisit(state),
      clearVisits: clearVisits(state),
      [UI]: (
        <section>
          <h1>{question}</h1>
          {isHost && (
            <div>
              <cf-input
                aria-label="Option title"
                placeholder="Enter a title and press Enter"
                value={state.optionDraft}
                oncf-input={setOptionDraft(state)}
                oncf-submit={addHere}
              />
            </div>
          )}
          {isHost && editing !== undefined && (
            <div>
              <cf-input
                aria-label="Edit option title"
                value={editing.title}
                oncf-submit={renameOption(state)}
              />
              <button type="button" onClick={cancelEdit(state)}>
                Cancel edit
              </button>
              <button
                type="button"
                onClick={() => removeHere({ option: editing })}
              >
                Confirm removal · {editing.title}
              </button>
            </div>
          )}
          {joined
            ? <button type="button" onClick={claimHere}>Claim host</button>
            : <button type="button" onClick={joinHere}>Join poll</button>}
          <ul>
            {people.map((person) => (
              <li>{person.profile.name ?? person.joinedName}</li>
            ))}
          </ul>
          <ol>
            {ranked.map(({ option, green, yellow, red }) => (
              <li>{option.title}: {green} green, {yellow} yellow, {red} red</li>
            ))}
          </ol>
          {winner !== undefined && <p>Top choice: {winner.option.title}</p>}
          {tallies.map(({ option, marks }) => (
            <article>
              <h2>{option.title}</h2>
              {option.imageUrl !== undefined && (
                <img alt="" src={option.imageUrl} />
              )}
              {joined &&
                colors.map((color) => (
                  <button
                    type="button"
                    aria-pressed={marks.some((vote) =>
                      vote.voter === own && vote.mark.color === color
                    )}
                    onClick={() => castHere({ option, color })}
                  >
                    {color}
                  </button>
                ))}
              {joined && (
                <button
                  type="button"
                  onClick={() => clearHere({ option })}
                >
                  Clear vote
                </button>
              )}
              {isHost && (
                <div>
                  <button
                    type="button"
                    onClick={() => edit({ option })}
                  >
                    Manage option
                  </button>
                  <button
                    type="button"
                    onClick={() => logHere({ option })}
                  >
                    Log visit
                  </button>
                </div>
              )}
            </article>
          ))}
          {isHost && (
            <button type="button" onClick={confirmReset(state)}>
              {state.confirmReset ? "Cancel reset" : "Reset votes"}
            </button>
          )}
          {visits.map((visit) => (
            <div>
              <strong>Visited {visit.title}</strong>
              {isHost && (
                <button
                  type="button"
                  onClick={() => forget({ visit })}
                >
                  Remove visit
                </button>
              )}
            </div>
          ))}
          {isHost && state.confirmReset && (
            <button type="button" onClick={resetHere}>
              Confirm reset
            </button>
          )}
        </section>
      ),
    };
  },
);
