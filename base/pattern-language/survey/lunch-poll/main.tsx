/**
 * Read-only current-day vote and ranking slice of Lunch Poll.
 * @jsxImportSource @commonfabric/pattern-language
 * @jsxImportSourceTypes @commonfabric/pattern-language
 */

// Exercise the same public import an external pattern uses.
// deno-lint-ignore cf-package/no-self-import
import {
  type JSX,
  pattern,
  type PerSpace,
  UI,
} from "@commonfabric/pattern-language";

export interface Option {
  title: string;
  imageUrl: string;
}

interface Profile {
  name?: string;
}

export interface Participant {
  profile?: Profile;
  name: string;
  color: string;
}

export type VoteColor = "green" | "yellow" | "red";

export interface CurrentVote {
  option?: Option;
  voter?: Profile;
  voteType: VoteColor;
}

interface CurrentDayInput {
  options: PerSpace<Option[]>;
  users: PerSpace<Participant[]>;
  // This slice starts at the existing current-day selection. See NEEDS.md.
  todaysVotes: PerSpace<CurrentVote[]>;
}

interface Tally {
  option: Option;
  green: number;
  yellow: number;
  red: number;
  voters: {
    voter: Profile | undefined;
    name: string;
    color: string;
    voteType: VoteColor;
  }[];
}

interface PollSummary {
  [UI]: JSX.Element;
  options: Tally[];
  ranked: Tally[];
  topChoice: Tally | undefined;
  todayVoteCount: number;
}

export default pattern<CurrentDayInput, PollSummary>(
  ({ options, users, todaysVotes }) => {
    const tallies = options.map((option) => {
      const votes = todaysVotes.filter((vote) => vote.option === option);
      return {
        option,
        green: votes.filter((vote) => vote.voteType === "green").length,
        yellow: votes.filter((vote) => vote.voteType === "yellow").length,
        red: votes.filter((vote) => vote.voteType === "red").length,
        voters: votes.map((vote) => {
          const voter = vote.voter;
          const person = voter === undefined
            ? undefined
            : users.find((user) => user.profile === voter);
          return {
            voter: vote.voter,
            name: person === undefined ? "" : person.name,
            color: person === undefined ? "#888" : person.color,
            voteType: vote.voteType,
          };
        }),
      };
    });
    const ranked = tallies.toSorted((a, b) =>
      (a.red - b.red) || (b.green - a.green)
    );
    // The current poll gates on all current-day votes, including a stored
    // vote whose option no longer resolves to a card.
    const topChoice = todaysVotes.length === 0 ? undefined : ranked[0];
    return {
      [UI]: (
        <section>
          {topChoice === undefined
            ? <p>No votes today</p>
            : <p>Top choice: {topChoice.option.title}</p>}
          <ul>
            {ranked.map((row) => (
              <li>
                {row.option.title}: {row.green} green, {row.yellow} yellow,{" "}
                {row.red} red
              </li>
            ))}
          </ul>
        </section>
      ),
      options: tallies,
      ranked,
      topChoice,
      todayVoteCount: todaysVotes.length,
    };
  },
);
