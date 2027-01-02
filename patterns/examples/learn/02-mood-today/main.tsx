/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * Asks how today feels, and gives the page a face and a color to match.
 *
 * New here: a union of texts as the type of a stored value, `switch`, a choice
 * among buttons, and a tint that depends on the choice.
 */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

/** A mood is one of these four texts. The compiler refuses any other. */
type Mood = "bright" | "calm" | "sad" | "angry";

interface State {
  mood: Default<Mood, "calm">;
}

/** Each button sends the mood that it stands for. */
const choose = handler<{ mood: Mood }, State>((event, s) => {
  s.mood = event.mood;
});

interface Look {
  color: string;
  /** Eyes and mouth, as lines on a square 100 wide and 100 high. */
  lines: string;
  advice: string;
}

/** The compiler reports a `switch` that leaves out one of the moods. */
function lookOf(mood: Mood): Look {
  switch (mood) {
    case "bright":
      return {
        color: "#ffc83d",
        lines: "M35 36v7 M65 36v7 M27 57Q50 86 73 57",
        advice: "Lovely. Share some of it.",
      };
    case "calm":
      return {
        color: "#7ccfb4",
        lines: "M35 40v4 M65 40v4 M35 64Q50 74 65 64",
        advice: "A good day to finish something slowly.",
      };
    case "sad":
      return {
        color: "#8fbcf0",
        lines: "M35 42v4 M65 42v4 M33 74Q50 58 67 74",
        advice: "Be kind to yourself. Call somebody you like.",
      };
    case "angry":
      return {
        color: "#ff8a75",
        lines: "M27 32L42 39 M73 32L58 39 M36 47v3 M64 47v3 M36 71h28",
        advice: "Take a walk before you answer that message.",
      };
  }
}

export default pattern((s: PatternState<State>) => {
  const pick = choose(s);
  const look = lookOf(s.mood);
  return {
    mood: s.mood,
    advice: look.advice,
    choose: pick,
    [TITLE]: "Mood today",
    [UI]: (
      // The tint: inside this theme, "primary" is the color of the mood. The
      // dark foreground is easy to read on all four, on light and dark pages.
      <cf-theme
        theme={{
          colors: { primary: look.color, primaryForeground: "#1f2933" },
        }}
      >
        <main style="display:grid;justify-items:center;gap:1.5rem;box-sizing:border-box;width:100%;max-width:26rem;margin:0 auto;padding:2rem 1rem;border-radius:1.5rem;text-align:center;background-color:var(--cf-theme-color-primary-soft)">
          <h1 style="margin:0;font-size:1.25rem">How does today feel?</h1>
          <div style="display:flex;border-radius:50%;background-color:var(--cf-theme-color-primary);color:var(--cf-theme-color-primary-foreground)">
            <svg
              viewBox="0 0 100 100"
              width="192"
              height="192"
              role="img"
              aria-label={`A face that looks ${s.mood}`}
            >
              <path
                d={look.lines}
                fill="none"
                stroke="currentColor"
                stroke-width="5"
                stroke-linecap="round"
              />
            </svg>
          </div>
          <p role="status" style="margin:0;font-size:1.125rem;font-weight:600">
            {look.advice}
          </p>
          <div
            role="group"
            aria-label="Mood"
            style="display:flex;flex-wrap:wrap;justify-content:center;gap:0.5rem"
          >
            <cf-button
              size="lg"
              color={s.mood === "bright" ? "primary" : "neutral"}
              aria-pressed={s.mood === "bright"}
              onClick={() => pick({ mood: "bright" })}
            >
              Bright
            </cf-button>
            <cf-button
              size="lg"
              color={s.mood === "calm" ? "primary" : "neutral"}
              aria-pressed={s.mood === "calm"}
              onClick={() => pick({ mood: "calm" })}
            >
              Calm
            </cf-button>
            <cf-button
              size="lg"
              color={s.mood === "sad" ? "primary" : "neutral"}
              aria-pressed={s.mood === "sad"}
              onClick={() => pick({ mood: "sad" })}
            >
              Sad
            </cf-button>
            <cf-button
              size="lg"
              color={s.mood === "angry" ? "primary" : "neutral"}
              aria-pressed={s.mood === "angry"}
              onClick={() => pick({ mood: "angry" })}
            >
              Angry
            </cf-button>
          </div>
        </main>
      </cf-theme>
    ),
  };
});
