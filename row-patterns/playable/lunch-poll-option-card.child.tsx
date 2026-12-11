import type { Verb } from "@commonfabric/pattern-language";
import {
  forwardChildPattern,
  type Integer,
} from "@commonfabric/pattern-language/prototype";

interface OptionCard {
  $key: string;
  title: string;
  red: Integer;
  green: Integer;
  yellow: Integer;
  rank: number;
}

interface PollCardModel {
  joined: boolean;
  canManage: boolean;
  visitCount: Integer;
  ownVotes: readonly { optionId: string; color: string }[];
}

interface OptionActions {
  cast: Verb<{ color: string }>;
  clearMyVote: Verb<Record<never, never>>;
  removeOption: Verb<Record<never, never>>;
  logVisit: Verb<Record<never, never>>;
}

export const PollOptionCard = forwardChildPattern(
  ["cast", "clearMyVote", "removeOption", "logVisit"],
  "optionId",
  (
    item: OptionCard,
    verbs: OptionActions,
    view: PollCardModel,
    _index: number,
  ) => (
    <li className="option" data-option={item.$key}>
      <span className="rank" aria-label={"Rank " + item.rank}>
        {"#" + item.rank}
      </span>
      <div className="poll-option-info">
        <h3>{item.title}</h3>
        {view.canManage && (
          <details className="poll-option-admin" data-writer-only="">
            <summary>{"Remove " + item.title}</summary>
            <p>
              Remove this option and hide its votes from the poll?
            </p>
            <button
              type="button"
              data-browser-activation=""
              onClick={() =>
                verbs.removeOption({})}
            >
              Yes, remove
            </button>
          </details>
        )}
        {(view.visitCount === 200 ? false : view.canManage) && (
          <button
            type="button"
            className="poll-visit-button"
            data-writer-only=""
            aria-label={"Log that we went to " + item.title +
              " (host)"}
            onClick={() => verbs.logVisit({})}
          >
            We went here
          </button>
        )}
        <p className="meta">
          {item.green}
          {" liked · "}
          {item.yellow}
          {" neutral · "}
          {item.red}
          {" ruled out"}
        </p>
      </div>
      {view.joined && (
        <div className="votes">
          <cf-button
            type="button"
            id={"vote-green-" + item.$key}
            className="vote green"
            data-readonly="disabled"
            aria-label={"Like " + item.title}
            aria-pressed={view.ownVotes.some((v) =>
              v.optionId === item.$key && v.color === "green"
            )}
            disabled={!view.joined}
            onClick={() => verbs.cast({ color: "green" })}
          >
            <span aria-hidden="true">🟢</span>
          </cf-button>
          <cf-button
            type="button"
            id={"vote-yellow-" + item.$key}
            className="vote yellow"
            data-readonly="disabled"
            aria-label={"Neutral " + item.title}
            aria-pressed={view.ownVotes.some((v) =>
              v.optionId === item.$key && v.color === "yellow"
            )}
            disabled={!view.joined}
            onClick={() => verbs.cast({ color: "yellow" })}
          >
            <span aria-hidden="true">🟡</span>
          </cf-button>
          <cf-button
            type="button"
            id={"vote-red-" + item.$key}
            className="vote red"
            data-readonly="disabled"
            aria-label={"Rule out " + item.title}
            aria-pressed={view.ownVotes.some((v) =>
              v.optionId === item.$key && v.color === "red"
            )}
            disabled={!view.joined}
            onClick={() => verbs.cast({ color: "red" })}
          >
            <span aria-hidden="true">🔴</span>
          </cf-button>
          <div className="poll-clear-slot">
            {view.ownVotes.some((v) => v.optionId === item.$key) && (
              <button
                type="button"
                className="text-button"
                data-readonly="disabled"
                aria-label={view.ownVotes.some((v) =>
                    v.optionId === item.$key && v.color === "green"
                  )
                  ? "Clear my green vote"
                  : view.ownVotes.some((v) =>
                      v.optionId === item.$key && v.color === "yellow"
                    )
                  ? "Clear my yellow vote"
                  : "Clear my red vote"}
                onClick={() => verbs.clearMyVote({})}
              >
                Clear my vote
              </button>
            )}
          </div>
        </div>
      )}
    </li>
  ),
);
