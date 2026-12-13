/** Shared ballot, roster policy, host actions, and session drafts. */

// deno-lint-ignore cf-package/no-self-import -- Use the public compiled row authoring surface.
import {
  type AuthoredByCurrentUser,
  type Confidential,
  type CurrentPrincipal,
  type Default,
  handler,
  type PatternState,
  type PerSession,
  type PerSpace,
  type PerUser,
  type Principal,
  type RepresentsCurrentUser,
  type RequiresIntegrity,
  type Statement,
  type WriteAuthorizedBy,
} from "@commonfabric/pattern-language";

import { calendar } from "./presentation.ts";

/** One independent rating for each restaurant. */
type Color = "green" | "yellow" | "red";

/** Session data readable by the actor. */
type Private<T> = Confidential<
  T,
  readonly [{
    type: "https://commonfabric.org/cfc/atom/User";
    subject: CurrentPrincipal;
  }]
>;

/** A profile binding attested for the current principal. */
type SelectedProfile = RequiresIntegrity<
  Profile,
  readonly [{
    kind: "represents-principal";
    subject: CurrentPrincipal;
  }]
>;

/** Profile supplied by the host. */
interface Profile {
  /** Principal represented by the binding. */
  principal: Principal;

  /** Current display name. */
  name?: string;
}

/** A signed roster entry tied to the selected profile. */
interface Participant extends Statement {
  /** Identity used for reference equality. */
  profile: RepresentsCurrentUser<Profile>;

  /** Snapshot taken on joining. */
  joinedName: string;
}

/** A shared suggestion in insertion order. */
interface Option {
  /** Place name for display and statistics. */
  title: string;

  /** Principal who added the option. */
  addedBy: Principal;

  /** Attribution captured when added. */
  addedByName: string;

  /** Insertion order for breaking rank ties. */
  position: number;

  /** Shared thumbnail, when available. */
  imageUrl?: string;
}

/** The pair of row references identifies a ballot slot. */
interface Vote {
  /** Profile that cast this vote. */
  voter: Profile;

  /** Restaurant receiving the vote. */
  option: Option;

  /** Authored choice with event seconds and UTC day. */
  mark: AuthoredByCurrentUser<{ color: Color; at: number; day: number }>;
}

/** Meal history survives option removal and vote reset. */
interface Visit {
  /** Place name for display and statistics. */
  title: string;

  /** Principal who recorded the meal. */
  loggedBy: Principal;

  /** Event time in seconds. */
  loggedAt: number;

  /** Calendar date in year, month, day order. */
  date: string;

  /** Frozen voter names, references, places, and colors. */
  votes: { voter: Profile; name: string; option: string; color: Color }[];
}

/** State visible to handlers before writer restrictions. */
interface Poll {
  /** Heading shown to every visitor. */
  question: Default<string, "Where should we eat?">;

  /** Identity used for reference equality. */
  profile?: SelectedProfile;

  /** Profile authorized to manage options and history. */
  host?: PerSpace<Profile>;

  /** Roster of signed joins. */
  people: PerSpace<Default<Participant[], []>>;

  /** Live suggestions in ballot order. */
  options: PerSpace<Default<Option[], []>>;

  /** Vote records for this collection. */
  votes: PerSpace<Default<Vote[], []>>;

  /** Meal log including frozen votes. */
  visits: PerSpace<Default<Visit[], []>>;

  /** Manual visit place draft. */
  visitTitle: PerSession<Private<Default<string, "">>>;

  /** Optional date draft, blank for today. */
  visitDate: PerSession<Private<Default<string, "">>>;

  /** Suggestion awaiting submission. */
  optionDraft: PerSession<Private<Default<string, "">>>;
}

/** References required to admit a vote. */
type Ballot = Pick<Poll, "profile" | "people" | "options" | "votes">;

/** Bindings required to authorize host actions. */
type Administration = Pick<Poll, "profile" | "host">;

/** Resolves the bound profile for this principal. */
export function selectedProfile(
  /** Identity used for reference equality. */
  profile: Poll["profile"],
  /** Principal represented by the binding. */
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

/** Adds the verified profile once and assigns the first host. */
export const join = handler<void, Pick<Poll, "host" | "profile" | "people">>(
  (_, state, { issuer }) => {
    const profile = selectedProfile(state.profile, issuer);
    if (profile === undefined) throw new Error("Your profile is unavailable.");
    const name = (profile.name ?? "").trim();
    if (name === "") throw new Error("Set a display name to join.");
    if (state.people.some((person) => person.profile === profile)) return;
    if (state.people.length === 0) state.host = profile;
    state.people.push({ profile, joinedName: name });
  },
);

/** Transfers hosting to the calling participant. */
export const claimHost = handler<
  void,
  Pick<Poll, "host" | "profile" | "people">
>(
  (_, state, { issuer }) => {
    const profile = selectedProfile(state.profile, issuer);
    if (
      profile === undefined ||
      !state.people.some((person) => person.profile === profile)
    ) throw new Error("Join the poll to claim host.");
    state.host = profile;
  },
);

/** Creates, updates, or toggles the caller’s mark on one option. */
export const cast = handler<{ option: Option; color: Color }, Ballot>(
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

/** Removes only the caller’s mark, including one from a prior day. */
export const clear = handler<
  { option: Option },
  Pick<Poll, "profile" | "votes">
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

/** Appends a host suggestion with its stable tie order and clears the draft. */
export const addOption = handler<
  { detail: { value: string } },
  Administration & Pick<Poll, "options" | "optionDraft">
>(
  ({ detail: { value } }, state, { issuer }) => {
    requireHost(state, issuer);
    const name = value.trim();
    if (name === "") return;
    const last = state.options.at(state.options.length - 1);
    state.options.push({
      title: name,
      addedBy: issuer,
      addedByName: state.profile === undefined ? "" : state.profile.name ?? "",
      position: last === undefined ? 1 : last.position + 1,
    });
    state.optionDraft = "";
  },
);

/** Keeps the option editor local to this session. */
export const setOptionDraft = handler<
  { detail: { value: string } },
  Pick<Poll, "optionDraft">
>(({ detail: { value } }, state) => {
  state.optionDraft = value;
});

/** Stores a host supplied HTTP or HTTPS thumbnail for a live option. */
export const saveImage = handler<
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

/** Discards a restaurant and every mark referring to it. */
export const removeOption = handler<
  { option: Option },
  Administration & Pick<Poll, "options" | "votes">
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

/** Clears current and stale votes while preserving visit snapshots. */
export const reset = handler<
  void,
  Administration & Pick<Poll, "votes">
>(
  (_, state, { issuer }) => {
    requireHost(state, issuer);
    resetBallot(state);
  },
);

/** Edits the place for a manual visit. */
export const setVisitTitle = handler<
  { detail: { value: string } },
  Pick<Poll, "visitTitle">
>(({ detail: { value } }, state) => {
  state.visitTitle = value;
});

/** Edits the business date independently of the event clock. */
export const setVisitDate = handler<
  { detail: { value: string } },
  Pick<Poll, "visitDate">
>(({ detail: { value } }, state) => {
  state.visitDate = value;
});

/** Snapshots today’s marks and retains the latest two hundred visits by date. */
export const logVisit = handler<
  { title: string; date: string },
  & Administration
  & Pick<
    Poll,
    "people" | "options" | "votes" | "visits" | "visitTitle" | "visitDate"
  >
>(({ title, date }, state, { issuer, time, utcDay }) => {
  requireHost(state, issuer);
  if (date !== "" && !/^\d{4}-\d{2}-\d{2}$/.test(date)) return;
  const place = title.trim();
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
    date: date === "" ? calendar(utcDay) : date,
    votes,
  });
  state.visitTitle = "";
  state.visitDate = "";
  if (state.visits.length > 200) {
    const byDate = state.visits.toSorted((a, b) =>
      a.date === b.date ? b.loggedAt - a.loggedAt : a.date < b.date ? 1 : -1
    );
    for (const visit of byDate.slice(200)) state.visits.remove(visit);
    let previous: Visit | undefined = undefined;
    for (const visit of byDate.slice(0, 200)) {
      if (previous !== undefined) state.visits.moveAfter(visit, previous);
      previous = visit;
    }
  }
});

/** Deletes a single visit and its snapshot. */
export const removeVisit = handler<
  { visit: Visit },
  Administration & Pick<Poll, "visits">
>(({ visit }, state, { issuer }) => {
  requireHost(state, issuer);
  if (state.visits.includes(visit)) state.visits.remove(visit);
});

/** Clears history independently of the open ballot. */
export const clearVisits = handler<
  void,
  Administration & Pick<Poll, "visits">
>(
  (_, state, { issuer }) => {
    requireHost(state, issuer);
    for (const visit of state.visits.slice()) state.visits.remove(visit);
  },
);

/** Shared poll with user scoped profile and restricted writers. */
export interface PollInput extends Poll {
  /** Roster of signed joins. */
  people: WriteAuthorizedBy<Poll["people"], typeof join>;

  /** Vote records for this collection. */
  votes: PerSpace<Default<RecordedVote[], []>>;

  /** Identity used for reference equality. */
  profile?: PerUser<SelectedProfile>;
}

/** Only the voting handler creates marks and their references. */
interface RecordedVote extends Vote {
  /** Authored choice with event seconds and UTC day. */
  mark: WriteAuthorizedBy<Vote["mark"], typeof cast>;

  /** Profile that cast this vote. */
  voter: WriteAuthorizedBy<Profile, typeof cast>;

  /** Restaurant receiving the vote. */
  option: WriteAuthorizedBy<Option, typeof cast>;
}
