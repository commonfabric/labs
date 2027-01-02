/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * Asks for the words of a language and brings each card back at the right time.
 *
 * New here: a tagged union for the progress of a card, a schedule that is
 * computed from it, `PerUser`, and keys: the space bar turns the card, and 1, 2
 * and 3 answer.
 */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSession,
  type PerUser,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

import { after, type Answer, inWords, type Progress } from "./schedule.ts";
import type { Starters } from "./starters.ts";

interface Card {
  front: string;
  back: string;
  sentence?: string;
}

/**
 * What is known about one card. A card without a review is new. The cards
 * themselves hold only texts, because starting rows cannot hold more.
 */
interface Review {
  card: Card;
  progress: Progress;
}

interface State {
  cards: Default<Card[], Starters>;

  /** Everybody shares the cards, and `PerUser` gives each person their own reviews. */
  reviews: PerUser<Default<Review[], []>>;

  /** The card whose back is showing. */
  turned: PerSession<Card | undefined>;
}

const turn = handler<{ card: Card }, State>(({ card }, s) => {
  s.turned = s.turned === card ? undefined : card;
});

const answer = handler<{ card: Card; answer: Answer }, State>((e, s, ctx) => {
  const { card } = e;
  const review = s.reviews.find((one) => one.card === card);
  const progress = after(review?.progress, e.answer, ctx.time);
  if (review === undefined) {
    s.reviews.push({ card, progress });
  } else {
    review.progress = progress;
  }
  s.turned = undefined;
});

/** Takes a card apart that is written as "il sale = the salt". */
const addCard = handler<{ text: string }, State>(({ text }, s) => {
  const [first = "", ...rest] = text.split("=");
  const front = first.trim();
  const back = rest.join("=").trim();
  if (front === "" || back === "") {
    throw new Error("Write both sides, such as: il sale = the salt");
  }
  s.cards.push({ front, back });
});

const removeCard = handler<{ card: Card }, State>(({ card }, s) => {
  const review = s.reviews.find((one) => one.card === card);
  if (review !== undefined) s.reviews.remove(review);
  s.cards.remove(card);
});

/** How the list of all cards describes one of them. */
function status(progress: Progress | undefined, now: number): string {
  if (progress === undefined) return "new";
  if (progress.due <= now) return "now";
  return `in ${inWords(progress.due - now)}`;
}

export default pattern((s: PatternState<State>, { time }) => {
  const now = time({ minutes: 1 });
  // Somebody else can remove a card that this person has a review of.
  const cards = new Set(s.cards);
  const reviews = s.reviews.filter((one) => cards.has(one.card));
  // A `Map` finds the progress of a card at once. Looking through the reviews for
  // each card with `find` would be so much work for 400 cards that the page could
  // not be opened any more. The `Set` above is there for the same reason.
  const progressOf = new Map<Card, Progress>();
  for (const one of reviews) progressOf.set(one.card, one.progress);
  const fresh = s.cards.filter((one) => !progressOf.has(one));
  const learning = reviews.filter((one) => one.progress.kind === "learning");
  const known = reviews.filter((one) => one.progress.kind === "known");

  // A card that is due comes first, and then the new ones.
  const next = reviews.toSorted((a, b) => a.progress.due - b.progress.due)
    .at(0);
  const wait = next === undefined ? 0 : next.progress.due - now;
  const due = next !== undefined && wait <= 0 ? next : undefined;
  // A turned card stays until it is answered, even when another one becomes due.
  const card = s.turned ?? due?.card ?? fresh.at(0);
  const progress = card === undefined ? undefined : progressOf.get(card);
  const turned = s.turned !== undefined;
  return {
    asks: card?.front,
    cards: s.cards.map((one) => ({
      front: one.front,
      back: one.back,
      status: status(progressOf.get(one), now),
    })),
    addCard: addCard(s),
    [TITLE]: "Flash cards",
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#2c6a4a", dark: "#8ed1ad" } }}>
        <main style="box-sizing:border-box;width:100%;max-width:34rem;margin:0 auto;padding:1.5rem 1rem 3rem">
          <div style="display:grid;grid-template-columns:repeat(3,1fr);gap:1rem;margin:0 0 2rem;text-align:center">
            <div>
              <strong style="font-size:1.5rem">{fresh.length}</strong>
              <div>new</div>
            </div>
            <div>
              <strong style="font-size:1.5rem">{learning.length}</strong>
              <div>learning</div>
            </div>
            <div>
              <strong style="font-size:1.5rem">{known.length}</strong>
              <div>known</div>
            </div>
          </div>
          {card === undefined
            ? (
              <p role="status" style="text-align:center;font-size:1.125rem">
                {next === undefined
                  ? "There are no cards. Add your first word below."
                  : `That is all for now. The next card comes in ${
                    inWords(wait)
                  }.`}
              </p>
            )
            : (
              <section aria-label="Question">
                <div style="position:relative">
                  <div style="position:absolute;inset:0;opacity:0.35;transform:rotate(2.5deg);background-color:var(--cf-theme-color-primary);border-radius:1rem" />
                  <div style="position:absolute;inset:0;opacity:0.6;transform:rotate(-1.5deg);background-color:var(--cf-theme-color-primary);border-radius:1rem" />
                  <button
                    type="button"
                    onClick={() => turn(s)({ card })}
                    style="position:relative;display:grid;place-items:center;box-sizing:border-box;width:100%;min-height:17rem;padding:1.5rem;font-family:inherit;color:var(--cf-theme-color-text);background-color:var(--cf-theme-color-surface);border:1px solid var(--cf-theme-color-border);border-radius:1rem;cursor:pointer"
                  >
                    <span style="display:grid;gap:0.75rem">
                      <span lang="it" style="font-size:2.25rem;font-weight:600">
                        {card.front}
                      </span>
                      {turned && (
                        <span style="display:grid;gap:0.75rem">
                          <span style="font-size:1.5rem;color:var(--cf-theme-color-primary)">
                            {card.back}
                          </span>
                          <em lang="it" style="font-size:1.0625rem">
                            {card.sentence}
                          </em>
                        </span>
                      )}
                    </span>
                  </button>
                </div>
                {turned
                  ? (
                    <div style="display:grid;grid-template-columns:repeat(3,minmax(0,1fr));gap:0.75rem;margin:1.5rem 0 0">
                      <div style="display:grid;gap:0.375rem">
                        <cf-button
                          size="lg"
                          variant="outline"
                          onClick={() =>
                            answer(s)({ card, answer: "again" })}
                        >
                          Again
                        </cf-button>
                        <small style="text-align:center;color:var(--cf-theme-color-text-muted)">
                          {inWords(after(progress, "again", 0).due)}
                        </small>
                      </div>
                      <div style="display:grid;gap:0.375rem">
                        <cf-button
                          size="lg"
                          variant="solid"
                          color="primary"
                          onClick={() => answer(s)({ card, answer: "good" })}
                        >
                          Good
                        </cf-button>
                        <small style="text-align:center;color:var(--cf-theme-color-text-muted)">
                          {inWords(after(progress, "good", 0).due)}
                        </small>
                      </div>
                      <div style="display:grid;gap:0.375rem">
                        <cf-button
                          size="lg"
                          variant="outline"
                          onClick={() => answer(s)({ card, answer: "easy" })}
                        >
                          Easy
                        </cf-button>
                        <small style="text-align:center;color:var(--cf-theme-color-text-muted)">
                          {inWords(after(progress, "easy", 0).due)}
                        </small>
                      </div>
                    </div>
                  )
                  : (
                    <p style="margin:1.5rem 0 0;text-align:center;color:var(--cf-theme-color-text-muted)">
                      Say it in English, then turn the card. On a keyboard, the
                      space bar turns it, and 1, 2 and 3 answer.
                    </p>
                  )}
                {
                  /* A key counts while something in the section has the focus,
                  such as the card. The space bar presses the card, as it
                  presses any button. */
                }
                {turned && (
                  <cf-keybind
                    code="Digit1"
                    oncf-keybind={() => answer(s)({ card, answer: "again" })}
                  />
                )}
                {turned && (
                  <cf-keybind
                    code="Digit2"
                    oncf-keybind={() => answer(s)({ card, answer: "good" })}
                  />
                )}
                {turned && (
                  <cf-keybind
                    code="Digit3"
                    oncf-keybind={() => answer(s)({ card, answer: "easy" })}
                  />
                )}
              </section>
            )}
          <details style="margin:3rem 0 0">
            <summary style="cursor:pointer">All {s.cards.length} cards</summary>
            <div style="margin:1rem 0">
              <cf-message-input
                aria-label="New card"
                placeholder="il sale = the salt"
                buttonText="Add"
                oncf-send={(e) => addCard(s)({ text: e.message })}
              />
            </div>
            {s.cards.map((one) => (
              <div style="display:flex;gap:0.75rem;align-items:center;padding:0.5rem 0;border-top:1px solid var(--cf-theme-color-border)">
                <span style="flex:1 1 0;min-width:0">
                  <strong lang="it">{one.front}</strong> {one.back}
                </span>
                <span style="color:var(--cf-theme-color-text-muted)">
                  {status(progressOf.get(one), now)}
                </span>
                <cf-button
                  variant="ghost"
                  aria-label={`Remove ${one.front}`}
                  onClick={() => removeCard(s)({ card: one })}
                >
                  ✕
                </cf-button>
              </div>
            ))}
          </details>
        </main>
      </cf-theme>
    ),
  };
});
