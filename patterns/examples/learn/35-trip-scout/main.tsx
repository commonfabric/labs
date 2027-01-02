/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * Collects things to do on a trip. People add what they know, and anybody can
 * send their own agent to look for more.
 *
 * New here: `agent`, which asks for a run of the person's agent, a verb that
 * the agent uses as a tool, `CommandByAction`, which makes a press an order to
 * the agent, and what to offer when a run has ended early.
 */

import {
  agent,
  type CommandByAction,
  type Default,
  handler,
  type InstanceRef,
  pattern,
  type PatternState,
  type Principal,
  TITLE,
  UI,
  type Wish,
} from "@commonfabric/pattern-language";

import { nameIn, type ProfileView } from "../people.ts";
import { Coast, type Kind, KindIcon } from "./pictures.tsx";

interface Idea {
  title: string;
  why: string;
  kind: Kind;
}

/** An idea of the page itself, and no row of the list. */
interface Tip {
  title: string;
  why: string;
  kind: Kind;
}

interface State {
  place: Default<string, "Lisbon">;
  ideas: Default<Idea[], []>;

  /**
   * What the agent has to look for. Only `ask` can write this field, and only
   * for a press on a control with the action "Ask". The agent therefore takes
   * the text as an order of the person who pressed. Any other text in the
   * prompt is only information for it.
   */
  wish: CommandByAction<Default<string, "">, typeof ask, "Ask", "TripScout">;

  /** Counts the presses, so that the same wish can start another run. */
  attempt: Default<number, 0>;
  stopped: Default<boolean, false>;
  asker?: Principal;
  askerProfile?: InstanceRef<ProfileView>;
  profile?: Wish<InstanceRef<ProfileView>, "home", "profile">;
}

const ask = handler<{ wish: string }, State>(({ wish }, s, { issuer }) => {
  // Trimming keeps the text an order. Any other change would make it a new
  // text that nobody has pressed.
  const text = wish.trim();
  if (text === "") throw new Error("Say what to look for.");
  s.wish = text;
  s.attempt += 1;
  s.stopped = false;
  s.asker = issuer;
  s.askerProfile = s.profile;
});

const stop = handler<void, State>((_, s) => {
  s.stopped = true;
});

/**
 * The tool of the agent. It is an ordinary verb, and the agent calls it with
 * the access of its person. A harness offers the verbs of the page that its
 * profile names as `target`, so that has to be this page.
 *
 * Stop ends the wait of this page, and the run itself can go on for a while.
 * Somebody may have asked again by then. So each call says which question it
 * answers, and what an older run still finds is refused.
 */
const suggest = handler<
  { attempt: number; title: string; why: string; kind: Kind },
  State
>(
  (e, s) => {
    if (s.wish === "" || s.stopped || e.attempt !== s.attempt) {
      throw new Error("Nobody is asking now.");
    }
    const title = e.title.trim();
    if (title === "") throw new Error("Give the idea a name.");
    if (s.ideas.some((idea) => idea.title === title)) return;
    s.ideas.push({ title, why: e.why, kind: e.kind });
  },
);

/** Adds an idea that a person typed or kept from the guidebook. */
const addIdea = handler<{ title: string; why: string; kind: Kind }, State>(
  (e, s) => {
    const title = e.title.trim();
    if (title === "") throw new Error("Give the idea a name.");
    if (s.ideas.some((idea) => idea.title === title)) return;
    s.ideas.push({ title, why: e.why, kind: e.kind });
  },
);

const remove = handler<{ idea: Idea }, State>(({ idea }, s) => {
  s.ideas.remove(idea);
});

const changePlace = handler<{ value: string }, State>(({ value }, s) => {
  const place = value.trim();
  if (place === "") throw new Error("Say where the trip goes.");
  s.place = place;
});

function askerName(
  asker: Principal | undefined,
  profile: InstanceRef<ProfileView> | undefined,
): string {
  const name = asker === undefined ? "" : nameIn(profile, asker);
  return name === "" ? "A friend" : name;
}

type StopClass =
  | "limit"
  | "gateway"
  | "canceled"
  | "configuration"
  | "refused"
  | "other";

/** What to do about a run that ended without a result. */
function advice(stopClass: StopClass | undefined): string {
  switch (stopClass) {
    case "gateway":
      return "This often passes. Try again in a moment.";
    case "limit":
      return "It has used up what it may spend on one run. Another run starts from the beginning.";
    case "configuration":
    case "refused":
      return "The same request ends in the same way until the settings of the agent change.";
    default:
      return "";
  }
}

export default pattern((s: PatternState<State>, { viewer }) => {
  const send = ask(s);
  const add = addIdea(s);
  const drop = remove(s);

  // While the request is undefined, nobody is asked. A new `key` starts a new
  // run. The wish is a part of its own: joined with other words, it would no
  // longer be the text that somebody pressed.
  const asked = s.wish !== "" && !s.stopped;
  const run = agent<{ summary: string }>(
    asked
      ? {
        prompt: [
          "Help to plan a trip. Call `suggest` once for each thing that you find. Leave out what is in `ideas`. The result is a summary in one sentence.",
          `The trip goes to ${s.place}. Send ${s.attempt} as \`attempt\` with each call.`,
          s.wish,
        ],
        inputs: { ideas: s.ideas },
        progress: true,
        key: s.attempt,
      }
      : undefined,
  );
  // `pending` is also true while there is no request. The page hides the
  // buttons that ask while `looking` holds, and the server refuses a press on a
  // control that is no longer shown. Two people who press at once start one run.
  const looking = asked && run.pending;

  const wishes = [
    `Find two places for lunch in ${s.place}`,
    `Find something for a rainy morning in ${s.place}`,
    `Find a view over ${s.place} without a queue`,
  ];
  // Something to begin with. A pattern that asks an agent cannot have starting
  // rows, so these are written here and become rows when somebody keeps them.
  const guidebook: Tip[] = [
    {
      title: "Tram 28",
      why: "It climbs through the old town. Go early, because it fills up.",
      kind: "do",
    },
    {
      title: "Miradouro da Senhora do Monte",
      why: "A wide view over the castle and the river.",
      kind: "see",
    },
    {
      title: "Custard tarts in Belém",
      why: "Best while they are still warm.",
      kind: "eat",
    },
  ];
  const isNew = guidebook.some((tip) =>
    !s.ideas.some((idea) => idea.title === tip.title)
  );
  return {
    place: s.place,
    ideas: s.ideas,
    looking,
    run,
    ask: send,
    stop: stop(s),
    suggest: suggest(s),
    add,
    [TITLE]: `A trip to ${s.place}`,
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#a34a1e", dark: "#f3a77c" } }}>
        <div style="display:grid;gap:1.75rem;box-sizing:border-box;width:100%;max-width:48rem;margin:0 auto;padding:1rem 1rem 3rem">
          <header style="display:grid;gap:1rem">
            <Coast sailing={looking} />
            <div style="display:flex;flex-wrap:wrap;align-items:end;gap:0.75rem 1.5rem">
              <h1 style="flex:1 1 16rem;margin:0;font-size:2rem;line-height:1.15">
                A trip to {s.place}
              </h1>
              <label style="display:flex;align-items:center;gap:0.5rem">
                Place
                <input
                  aria-label="Place"
                  value={s.place}
                  onChange={changePlace(s)}
                  style="width:10rem;padding:0.5rem 0.75rem;font-family:inherit;font-size:1rem;color:var(--cf-theme-color-text);background-color:var(--cf-theme-color-surface);border:1px solid var(--cf-theme-color-border);border-radius:var(--cf-theme-border-radius)"
                />
              </label>
            </div>
          </header>

          <section style="display:grid;gap:1rem;padding:1.25rem;border:1px solid var(--cf-theme-color-border);border-radius:var(--cf-theme-border-radius);background-color:var(--cf-theme-color-surface)">
            <h2 style="margin:0;font-size:1.125rem">
              {looking
                ? s.asker === viewer
                  ? "Your agent is looking"
                  : `${askerName(s.asker, s.askerProfile)} sent an agent`
                : asked && run.result !== undefined
                ? "The agent is done"
                : "Send your agent to look"}
            </h2>

            {looking && (
              <div
                role="status"
                style="display:grid;gap:0.75rem;justify-items:start"
              >
                <p style="margin:0;font-size:1.25rem">{s.wish}</p>
                <p style="margin:0;color:var(--cf-theme-color-text-muted)">
                  {run.progress?.message ??
                    "Waiting for an agent of the person who asked. It begins as soon as one is running."}
                </p>
                <cf-button variant="outline" onClick={stop(s)}>Stop</cf-button>
              </div>
            )}

            {asked && run.result !== undefined && (
              <div role="status" style="display:grid;gap:0.25rem">
                <p style="margin:0;color:var(--cf-theme-color-text-muted)">
                  {s.wish}
                </p>
                <p style="margin:0;font-size:1.25rem">{run.result.summary}</p>
              </div>
            )}

            {asked && run.error !== undefined && (
              // The button orders what the paragraph above it says, so it
              // discloses that text. Both have to be in the same block.
              <div
                role="status"
                style="display:grid;gap:0.75rem;justify-items:start"
              >
                <p style="margin:0;font-size:1.25rem">{s.wish}</p>
                <p style="margin:0;color:var(--cf-theme-color-text-muted)">
                  {run.error} {advice(run.stopClass)}
                </p>
                <cf-button
                  color="primary"
                  variant="solid"
                  data-ui-pattern="TripScout"
                  data-ui-event-integrity="TripScout"
                  data-ui-action="Ask"
                  discloses={[s.wish]}
                  onClick={() =>
                    send({ wish: s.wish })}
                >
                  Try again
                </cf-button>
              </div>
            )}

            {!looking && (
              <div style="display:grid;gap:0.75rem">
                {/* Without aria-label a screen reader keeps the first text. */}
                <div style="display:flex;flex-wrap:wrap;gap:0.5rem">
                  {wishes.map((wish) => (
                    <cf-button
                      variant="outline"
                      aria-label={wish}
                      data-ui-pattern="TripScout"
                      data-ui-event-integrity="TripScout"
                      data-ui-action="Ask"
                      discloses={[wish]}
                      onClick={() => send({ wish })}
                    >
                      {wish}
                    </cf-button>
                  ))}
                </div>
                <cf-message-input
                  aria-label="Something else to look for"
                  placeholder="Or say what to look for"
                  buttonText="Ask"
                  data-ui-pattern="TripScout"
                  data-ui-event-integrity="TripScout"
                  data-ui-action="Ask"
                  oncf-send={(e) => send({ wish: e.message })}
                />
              </div>
            )}
          </section>

          <section style="display:grid;gap:1.25rem">
            <h2 style="margin:0;font-size:1.125rem">Things to do</h2>
            {s.ideas.length === 0 && (
              <p style="margin:0;color:var(--cf-theme-color-text-muted)">
                Nothing on your list yet.
              </p>
            )}
            {s.ideas.map((idea) => (
              <article style="display:grid;grid-template-columns:40px 1fr auto;gap:0.25rem 1rem;align-items:center">
                <KindIcon kind={idea.kind} />
                <div>
                  <strong>{idea.title}</strong>
                  <div style="color:var(--cf-theme-color-text-muted)">
                    {idea.why}
                  </div>
                </div>
                {/* Closed, so that a double click removes one idea. */}
                <details style="align-self:start;text-align:right">
                  <summary style="color:var(--cf-theme-color-text-muted)">
                    More
                  </summary>
                  <cf-button
                    variant="outline"
                    aria-label={`Remove ${idea.title}`}
                    onClick={() => drop({ idea })}
                  >
                    Remove
                  </cf-button>
                </details>
              </article>
            ))}
            <cf-message-input
              aria-label="An idea of your own"
              placeholder="An idea of your own"
              buttonText="Add"
              oncf-send={(e) => add({ title: e.message, why: "", kind: "do" })}
            />
          </section>

          {s.place === "Lisbon" && isNew && (
            <section style="display:grid;gap:1.25rem">
              <h2 style="margin:0;font-size:1.125rem">
                What Lisbon is known for
              </h2>
              {guidebook.map((tip) =>
                !s.ideas.some((idea) => idea.title === tip.title) && (
                  <article style="display:grid;grid-template-columns:40px 1fr auto;gap:0.25rem 1rem;align-items:center">
                    <KindIcon kind={tip.kind} />
                    <div>
                      <strong>{tip.title}</strong>
                      <div style="color:var(--cf-theme-color-text-muted)">
                        {tip.why}
                      </div>
                    </div>
                    <cf-button
                      variant="outline"
                      aria-label={`Keep ${tip.title}`}
                      onClick={() =>
                        add({ title: tip.title, why: tip.why, kind: tip.kind })}
                    >
                      Keep
                    </cf-button>
                  </article>
                )
              )}
            </section>
          )}
        </div>
      </cf-theme>
    ),
  };
});
