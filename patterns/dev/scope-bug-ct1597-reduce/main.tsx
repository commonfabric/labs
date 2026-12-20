// PATTERN TIER: fixture — scaffolding that pins a bug or drives the
// runtime. Do not copy from this file. Tiers: patterns/README.md
/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** Renders the first option and ranks lunch choices by vetoes and approvals. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSpace,
  UI,
} from "@commonfabric/pattern-language";

// deno-lint-ignore ban-types -- Clicks carry no data.
type Click = {};

interface User {
  name: string;
  color: string;
  joinedAt: number;
}

interface Option {
  id: string;
  title: string;
  addedByName: string;
}

type Color = "green" | "yellow" | "red";

interface Vote {
  voterName: string;
  optionId: string;
  voteType: Color;
}

type State = {
  serial: Default<number, 0>;
  question: PerSpace<Default<string, "Where should we eat?">>;
  users: PerSpace<Default<User[], []>>;
  options: PerSpace<Default<Option[], []>>;
  votes: PerSpace<Default<Vote[], []>>;
  adminName: PerSpace<Default<string, "">>;
  // This reduced fixture shares one active seat across the entire space.
  myName: PerSpace<Default<string, "">>;
  joinName: PerSpace<Default<string, "">>;
  optionDraft: PerSpace<Default<string, "">>;
};

function userColor(index: number): string {
  return ["#2f8a64", "#c2573a", "#3b4a6b", "#a33b35", "#b27722", "#7c3aed"].at(
    index % 6,
  ) ?? "#2f8a64";
}

function admin(me: string, host: string): boolean {
  return me.trim() !== "" && me.trim() === host.trim();
}

function canJoin(s: PatternState<State>, who: string): boolean {
  return who !== "" && s.myName.trim() === "" &&
    !s.users.some((u) => u.name === who);
}

// Row allocation belongs to the handler. The form sends a payloadless click,
// while a caller can override the draft by supplying a name.
const joinAs = handler<{ name?: string }, State>(({ name }, s, { time }) => {
  const who = (name ?? s.joinName).trim();
  if (!canJoin(s, who)) return;
  s.users.push({
    name: who,
    color: userColor(s.users.length),
    joinedAt: time * 1000,
  });
  s.myName = who;
  s.joinName = "";
  if (s.adminName.trim() === "") s.adminName = who;
});

const joinFromForm = handler<Click, State>((_, s, { time }) => {
  const who = s.joinName.trim();
  if (!canJoin(s, who)) return;
  s.users.push({
    name: who,
    color: userColor(s.users.length),
    joinedAt: time * 1000,
  });
  s.myName = who;
  s.joinName = "";
  if (s.adminName.trim() === "") s.adminName = who;
});

function optionId(s: PatternState<State>, time: number): string {
  s.serial += 1;
  const id = `o_${time}_${s.serial}`;
  if (s.options.some((o) => o.id === id)) {
    throw new Error("Duplicate option ID.");
  }
  return id;
}

const addOption = handler<{ title?: string }, State>(
  ({ title }, s, { time }) => {
    if (!admin(s.myName, s.adminName)) return;
    const text = (title ?? s.optionDraft).trim();
    if (text === "") return;
    const id = optionId(s, time);
    s.options.push({ id, title: text, addedByName: s.myName.trim() });
    s.optionDraft = "";
  },
);

const addFromForm = handler<Click, State>((_, s, { time }) => {
  if (!admin(s.myName, s.adminName)) return;
  const text = s.optionDraft.trim();
  if (text === "") return;
  const id = optionId(s, time);
  s.options.push({ id, title: text, addedByName: s.myName.trim() });
  s.optionDraft = "";
});

const removeOption = handler<{ optionId: string }, State>(({ optionId }, s) => {
  if (!admin(s.myName, s.adminName)) return;
  const option = s.options.find((row) => row.id === optionId);
  if (option === undefined) return;
  s.options.remove(option);
  for (const vote of s.votes.filter((v) => v.optionId === optionId)) {
    s.votes.remove(vote);
  }
});

const castVote = handler<{ optionId: string; voteType: Color }, State>(
  ({ optionId, voteType }, s) => {
    const me = s.myName.trim();
    if (me === "") return;
    const previous = s.votes.find((v) =>
      v.optionId === optionId && v.voterName === me
    );
    if (previous === undefined) {
      s.votes.push({ voterName: me, optionId, voteType });
    } else if (previous.voteType === voteType) s.votes.remove(previous);
    else previous.voteType = voteType;
  },
);

const clearMyVote = handler<{ optionId: string }, State>(({ optionId }, s) => {
  const me = s.myName.trim();
  if (me === "") return;
  for (
    const vote of s.votes.filter((v) =>
      v.optionId === optionId && v.voterName === me
    )
  ) s.votes.remove(vote);
});

const resetVotes = handler<Click, State>((_, s) => {
  if (!admin(s.myName, s.adminName)) return;
  for (const vote of s.votes.slice(0)) s.votes.remove(vote);
});

const editName = handler<{ value: string }, State>(({ value }, s) => {
  s.joinName = value;
});

const editTitle = handler<{ value: string }, State>(({ value }, s) => {
  s.optionDraft = value;
});

function voteStyle(mine: string, color: string): string {
  if (mine === "") return "";
  if (mine !== color) return "opacity: 0.4;";
  if (color === "green") {
    return "background-color: #22c55e; color: white; font-weight: bold; border: 2px solid #16a34a;";
  }
  if (color === "yellow") {
    return "background-color: #eab308; color: white; font-weight: bold; border: 2px solid #ca8a04;";
  }
  if (color === "red") {
    return "background-color: #ef4444; color: white; font-weight: bold; border: 2px solid #dc2626;";
  }
  return "";
}

export default pattern((s: PatternState<State>) => {
  const join = joinAs(s);
  const add = addOption(s);
  const remove = removeOption(s);
  const cast = castVote(s);
  const clear = clearMyVote(s);
  const reset = resetVotes(s);
  const me = s.myName.trim();
  const isJoined = me !== "";
  const isAdmin = admin(me, s.adminName);
  const minimalNullable = s.options.at(0)?.title;
  const ranked = s.options.map((option) => ({
    id: option.id,
    red: s.votes.filter((v) =>
      v.optionId === option.id && v.voteType === "red"
    ).length,
    green: s.votes.filter((v) =>
      v.optionId === option.id && v.voteType === "green"
    ).length,
  })).toSorted((a, b) => a.red !== b.red ? a.red - b.red : b.green - a.green);
  const rows = s.options.map((option) => {
    const mine = s.votes.find((v) =>
      v.voterName === me && v.optionId === option.id
    );
    const color = mine === undefined || !isJoined ? "" : `${mine.voteType}`;
    return {
      id: option.id,
      title: option.title,
      addedByName: option.addedByName,
      rank: ranked.findIndex((r) => r.id === option.id) + 1,
      chosen: color !== "",
      green: voteStyle(color, "green"),
      yellow: voteStyle(color, "yellow"),
      red: voteStyle(color, "red"),
    };
  });
  return {
    name: "Cozy lunch poll",
    question: s.question,
    users: s.users.map((u) => ({
      name: u.name,
      color: u.color,
      joinedAt: u.joinedAt,
    })),
    votes: s.votes.map((v) => ({
      optionId: v.optionId,
      voterName: v.voterName,
      voteType: v.voteType,
    })),
    options: rows,
    adminName: s.adminName,
    myName: s.myName,
    userCount: s.users.length,
    optionCount: s.options.length,
    voteCount: s.votes.length,
    isJoined,
    isAdmin,
    joinAs: join,
    addOption: add,
    removeOption: remove,
    castVote: cast,
    clearMyVote: clear,
    resetVotes: reset,
    [UI]: (
      <section style="display:grid;gap:1rem;padding:1rem;max-width:720px;margin:auto">
        <h2 role="heading">{s.question}</h2>
        <div style="padding:1rem;background-color:#fef3c7">
          <input
            aria-label="Your name"
            value={s.joinName}
            onChange={editName(s)}
          />
          <button type="button" onClick={joinFromForm(s)}>Join</button>
        </div>
        <div role="status">
          {`minimal nullable: ${minimalNullable ?? "null"}`}
        </div>
        <div style="padding:1rem;background-color:#eff6ff">
          <input
            aria-label="Option"
            value={s.optionDraft}
            onChange={editTitle(s)}
          />
          <button type="button" onClick={addFromForm(s)}>Add</button>
          <button type="button" onClick={reset}>Reset votes</button>
        </div>
        {rows.map((row) => (
          <article style="display:flex;gap:0.5rem;padding:1rem;border:1px solid #ddd">
            <span role="note">
              {`#${row.rank} ${row.title} added by ${row.addedByName}`}
            </span>
            {isJoined && (
              <div>
                <button
                  type="button"
                  aria-label={`Love ${row.title}`}
                  style={row.green}
                  onClick={() => cast({ optionId: row.id, voteType: "green" })}
                >
                  🟢
                </button>
                <button
                  type="button"
                  aria-label={`Maybe ${row.title}`}
                  style={row.yellow}
                  onClick={() => cast({ optionId: row.id, voteType: "yellow" })}
                >
                  🟡
                </button>
                <button
                  type="button"
                  aria-label={`Veto ${row.title}`}
                  style={row.red}
                  onClick={() => cast({ optionId: row.id, voteType: "red" })}
                >
                  🔴
                </button>
                {row.chosen && (
                  <button
                    type="button"
                    aria-label={`Clear ${row.title}`}
                    onClick={() => clear({ optionId: row.id })}
                  >
                    Clear
                  </button>
                )}
                {isAdmin && (
                  <button
                    type="button"
                    aria-label={`Remove ${row.title}`}
                    onClick={() => remove({ optionId: row.id })}
                  >
                    ✕
                  </button>
                )}
              </div>
            )}
          </article>
        ))}
      </section>
    ),
  };
});
