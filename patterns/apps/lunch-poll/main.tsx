// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Lunch Poll's shared ballot, roster, host controls, and visit history. */

import {
  type AuthoredByCurrentUser,
  type BlobRef,
  type Confidential,
  type CurrentPrincipal,
  type Default,
  handler,
  type InstanceRef,
  isUnavailable,
  pattern,
  type PatternState,
  type PerSession,
  type PerSpace,
  type PerUser,
  type Principal,
  principalOf,
  type RepresentsCurrentUser,
  UI,
  type Verb,
  type Wish,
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

/** What a public profile space exports (`patterns/system/profile`). */
interface ProfileView {
  profile?: { principal: Principal; displayName: string; picture?: BlobRef };
}

/** The issuer identifies the ballot even after a profile change. */
interface Participant {
  principal: RepresentsCurrentUser<Principal>;
  joinedName: AuthoredByCurrentUser<string>;
}

interface Option {
  title: string;
  addedBy: Principal;
  image?: BlobRef;

  /** Outside address of a picture, shown as a link. */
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
  voter: VoteField<Participant>;
  option: VoteField<Option>;
  mark: VoteField<
    AuthoredByCurrentUser<{ color: Color; at: number; day: number }>
  >;
}

interface Visit {
  title: string;
  loggedBy: Principal;
  loggedAt: number;
  votes: { voter: Participant; name: string; option: string; color: Color }[];
}

export interface Poll {
  question: Default<string, "Where should we eat?">;
  profile?: Wish<InstanceRef<ProfileView>, "home", "profile">;
  host?: PerSpace<Participant>;
  people: PerSpace<WriteAuthorizedBy<Default<Participant[], []>, typeof join>>;
  options: PerSpace<Default<Option[], []>>;
  votes: PerSpace<Default<Vote[], []>>;
  visits: PerSpace<Default<Visit[], []>>;
  editing?: PerUser<Option>;
  optionDraft: PerSession<Private<Default<string, "">>>;
  confirmReset: PerSession<Private<Default<boolean, false>>>;
}

type Ballot = Pick<Poll, "people" | "options" | "votes">;
type Administration = Pick<Poll, "host">;

/** Resolves the verified display name from the bound Profile space. */
function selectedProfileName(
  profile: Poll["profile"],
  principal: Principal,
): string {
  if (profile === undefined || isUnavailable(profile.profile)) return "";
  const record = profile.profile;
  return record !== undefined &&
      principalOf(record.principal, "represents-principal") === principal
    ? record.displayName
    : "";
}

/** Only the principal recorded as host can change the poll. */
function requireHost(state: Administration, issuer: Principal): void {
  if (state.host?.principal !== issuer) {
    throw new Error("Only the host can change the poll.");
  }
}

type Roster = Pick<Poll, "host" | "people">;

/** The gesture supplies a display name. Only the issuer identifies the voter. */
const join: (state: Roster) => Verb<{ name: string }> = handler<
  { name: string },
  Roster
>(
  ({ name }, state, { issuer }) => {
    const joinedName = name.trim();
    if (joinedName === "") {
      throw new Error("Set a display name in Home to join.");
    }
    if (state.people.some((person) => person.principal === issuer)) return;
    state.people.push({ principal: issuer, joinedName });
    if (state.people.length === 1) state.host = state.people.at(0);
  },
);

const claimHost = handler<void, Roster>(
  (_, state, { issuer }) => {
    const person = state.people.find((p) => p.principal === issuer);
    if (person === undefined) {
      throw new Error("Join the poll to claim host.");
    }
    state.host = person;
  },
);

const cast: (state: Ballot) => Verb<{ option: Option; color: Color }> = handler<
  { option: Option; color: Color },
  Ballot
>(
  ({ option, color }, state, { issuer, time, utcDay }) => {
    const person = state.people.find((p) => p.principal === issuer);
    if (person === undefined) {
      throw new Error("Join the poll before voting.");
    }
    if (!state.options.includes(option)) throw new Error("Option unavailable.");

    const previous = state.votes.find((vote) =>
      vote.option === option && vote.voter === person
    );
    if (previous === undefined) {
      state.votes.push({
        option,
        voter: person,
        mark: { color, at: time, day: utcDay },
      });
    } else if (previous.mark.color === color && previous.mark.day === utcDay) {
      state.votes.remove(previous);
    } else {
      previous.mark = { color, at: time, day: utcDay };
    }
  },
);

type Votes = Pick<Poll, "votes">;

const clear: (state: Votes) => Verb<{ option: Option }> = handler<
  { option: Option },
  Votes
>(
  ({ option }, { votes }, { issuer }) => {
    const vote = votes.find((row) =>
      row.option === option && row.voter.principal === issuer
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

/** Records an outside address, which the option shows as a link. */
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

/** Stores a picture for the option the host is editing. */
const storeImage = handler<
  { files: { file: BlobRef; name: string }[] },
  Editor
>(
  ({ files }, state, { issuer }) => {
    requireHost(state, issuer);
    const option = state.editing;
    const picked = files.find(({ file }) => file.type.startsWith("image/"));
    if (option === undefined || !state.options.includes(option)) {
      throw new Error("Option unavailable.");
    }
    if (picked === undefined) {
      throw new Error("Choose an image file.");
    }
    option.image = picked.file;
  },
);

type Removal = Administration & Pick<Poll, "options" | "votes" | "editing">;

const removeOption: (state: Removal) => Verb<{ option: Option }> = handler<
  { option: Option },
  Removal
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
function resetBallot(state: PatternState<Votes>): void {
  for (const vote of state.votes.slice()) state.votes.remove(vote);
}

type Reset = Administration & Pick<Poll, "votes" | "confirmReset">;

const reset: (state: Reset) => Verb<void> = handler<void, Reset>(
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
    return {
      voter: vote.voter,
      name: vote.voter.joinedName,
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

/** Formats the counts for one option in the ranking. */
function tallyText(title: string, green: number, yellow: number, red: number) {
  return `${title}: ${green} green, ${yellow} yellow, ${red} red`;
}

/** Previews a vote for today. Choosing the current color clears the vote. */
function pendingTally(
  title: string,
  green: number,
  yellow: number,
  red: number,
  current: string,
  choice: string,
) {
  const next = choice === current ? "" : choice;
  return tallyText(
    title,
    green - (current === "green" ? 1 : 0) + (next === "green" ? 1 : 0),
    yellow - (current === "yellow" ? 1 : 0) + (next === "yellow" ? 1 : 0),
    red - (current === "red" ? 1 : 0) + (next === "red" ? 1 : 0),
  );
}

// Tests bind these handlers without the controls that lead to them.
export {
  addOption,
  cast,
  claimHost,
  clear,
  join,
  logOption,
  removeOption,
  renameOption,
  reset,
  selectOption,
};

/** Renders member controls in option order and a separate shared ranking. */
export const LunchPoll = pattern(
  (state: PatternState<Poll>, { viewer, utcDay }) => {
    const { question, people, options, votes, host, profile, visits } = state;
    const name = selectedProfileName(profile, viewer);
    const joined = people.some((person) => person.principal === viewer);
    const isHost = host?.principal === viewer;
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
    const ballots = tallies.map(({ option, marks, green, yellow, red }) => {
      const mine = marks.find((vote) => vote.voter.principal === viewer);
      return {
        option,
        green,
        yellow,
        red,
        current: mine === undefined ? "" : `${mine.mark.color}`,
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
      storeImage: storeImage(state),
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
            : (
              <button type="button" onClick={() => joinHere({ name })}>
                Join poll
              </button>
            )}
          <ul>
            {people.map((person) => (
              <li>
                <cf-author
                  role="note"
                  aria-label="Participant"
                  $value={person.joinedName}
                />
                <small
                  role="note"
                  aria-label="Nickname"
                  style="display:inline-block;margin-left:0.3em"
                >
                  Nickname: {person.joinedName}
                </small>
              </li>
            ))}
          </ul>
          <ol>
            {ranked.map(({ option, green, yellow, red }) => (
              <li>
                <span data-pending-output={option.title}>
                  {tallyText(option.title, green, yellow, red)}
                </span>
              </li>
            ))}
          </ol>
          {winner !== undefined && <p>Top choice: {winner.option.title}</p>}
          {ballots.map(({ option, green, yellow, red, current }) => (
            <article>
              <h2>{option.title}</h2>
              {option.image !== undefined && (
                <img alt={option.title} src={option.image} />
              )}
              {option.image === undefined && option.imageUrl !== undefined && (
                <a href={option.imageUrl}>Picture</a>
              )}
              {joined &&
                colors.map((color) => (
                  <button
                    type="button"
                    aria-pressed={current === color}
                    data-pending-group={option.title}
                    data-pending-pressed={current !== color ? "true" : "false"}
                    data-pending-rest="false"
                    data-pending-text={pendingTally(
                      option.title,
                      green,
                      yellow,
                      red,
                      current,
                      color,
                    )}
                    onClick={() => castHere({ option, color })}
                  >
                    {color}
                  </button>
                ))}
              {joined && (
                <button
                  type="button"
                  data-pending-group={option.title}
                  data-pending-text={pendingTally(
                    option.title,
                    green,
                    yellow,
                    red,
                    current,
                    "",
                  )}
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
                  {
                    // The picker belongs to one option. It goes away when the
                    // host turns to another one, which ends its upload.
                    editing === option && (
                      <cf-file
                        aria-label="Option picture"
                        oncf-files={storeImage(state)}
                      />
                    )
                  }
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
