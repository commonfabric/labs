// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Lunch Poll's shared ballot, roster, host controls, and visit history. */

// deno-lint-ignore cf-package/no-self-import -- This survey exercises the public authoring entry point.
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
  type WritePolicyAnyOf,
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

/** Clearing a vote, removing its option and resetting the poll each write the whole vote. */
type VoteField<T> = WritePolicyAnyOf<T, [
  WriteAuthorizedBy<unknown, typeof cast>,
  WriteAuthorizedBy<unknown, typeof clear>,
  WriteAuthorizedBy<unknown, typeof removeOption>,
  WriteAuthorizedBy<unknown, typeof reset>,
]>;

interface Vote {
  voter: VoteField<Profile>;
  option: VoteField<Option>;
  mark: VoteField<
    AuthoredByCurrentUser<{ color: Color; at: number; day: number }>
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
  optionDraft: PerSession<Private<Default<string, "">>>;
  removeTarget?: PerSession<Private<Option>>;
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

type VoterState = Pick<Poll, "profile" | "votes">;

const clear: (state: VoterState) => Verb<{ option: Option }> = handler<
  { option: Option },
  VoterState
>(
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
  Administration & Pick<Poll, "options">
>(
  ({ detail: { value } }, state, { issuer }) => {
    requireHost(state, issuer);
    const name = value.trim();
    if (name === "") return;
    state.options.push({ title: name, addedBy: issuer });
  },
);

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
  if (!/^https?:\/\/[^/\s]+[^\s]*$/i.test(candidate)) {
    throw new Error("Image URL is unsupported.");
  }
  option.imageUrl = candidate;
});

type RemovalState =
  & Administration
  & Pick<Poll, "options" | "removeTarget">;

const chooseRemoval = handler<{ option?: Option }, RemovalState>(
  ({ option }, state, { issuer }) => {
    requireHost(state, issuer);
    if (option !== undefined && !state.options.includes(option)) return;
    state.removeTarget = option;
  },
);

type Removal = Administration & Pick<Poll, "options" | "votes">;

const removeOption: (state: Removal) => Verb<{ option: Option }> = handler<
  { option: Option },
  Removal
>(({ option }, state, { issuer }) => {
  requireHost(state, issuer);
  if (!state.options.includes(option)) return;
  for (const vote of state.votes.filter((vote) => vote.option === option)) {
    state.votes.remove(vote);
  }
  state.options.remove(option);
});

/** Clears the full collection in a single host event. */
function resetBallot(state: PatternState<Pick<Poll, "votes">>): void {
  for (const vote of state.votes.slice()) state.votes.remove(vote);
}

type Reset = Administration & Pick<Poll, "votes">;

const reset: (state: Reset) => Verb<void> = handler<void, Reset>(
  (_, state, { issuer }) => {
    requireHost(state, issuer);
    resetBallot(state);
  },
);

const logVisit = handler<
  { option?: Option; title?: string },
  Administration & Pick<Poll, "people" | "options" | "votes" | "visits">
>(({ option, title }, state, { issuer, time, utcDay }) => {
  requireHost(state, issuer);
  const name = (title ?? "").trim();
  const listed = state.options.find((row) => row === option);
  const place = name || listed?.title || "";
  if (place === "") throw new Error("Name a place for this visit.");
  const votes = state.votes.filter((vote) =>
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
  state.visits.push({
    title: place,
    loggedBy: issuer,
    loggedAt: time,
    votes,
  });
  if (state.visits.length > 200) {
    const byDate = state.visits.toSorted((a, b) => b.loggedAt - a.loggedAt);
    for (const visit of byDate.slice(200)) state.visits.remove(visit);
    let previous: Visit | undefined = undefined;
    for (const visit of byDate.slice(0, 200)) {
      if (previous !== undefined) state.visits.moveAfter(visit, previous);
      previous = visit;
    }
  }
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
    const chooseRemovalHere = chooseRemoval(state);
    const removeHere = removeOption(state);
    const logHere = logVisit(state);
    const resetHere = reset(state);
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
      logVisit: logHere,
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
                <a href={option.imageUrl}>Picture</a>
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
                    onClick={() => logHere({ option })}
                  >
                    Log visit
                  </button>
                  {state.removeTarget === option
                    ? (
                      <button
                        type="button"
                        onClick={() => removeHere({ option })}
                      >
                        Confirm removal
                      </button>
                    )
                    : (
                      <button
                        type="button"
                        onClick={() => chooseRemovalHere({ option })}
                      >
                        Remove option
                      </button>
                    )}
                </div>
              )}
            </article>
          ))}
          {isHost && (
            <button type="button" onClick={confirmReset(state)}>
              {state.confirmReset ? "Cancel reset" : "Reset votes"}
            </button>
          )}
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
