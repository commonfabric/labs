/** @jsxImportSource @commonfabric/pattern-language */

/** Parts of the page that show plain values and have no buttons of their own. */

import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";

import { Judge } from "./art.tsx";
import { H2, NOTE, SLAB, SMALL, WIDE } from "./look.ts";

/** The head of the page, printed like the top of a carton. */
export const Head = pattern(({ line }: PatternState<{ line: string }>) => ({
  [UI]: (
    <header style="background:#2a6f97;color:#fffaf0;border-bottom:10px solid #1d3557">
      <div
        style={`${WIDE};display:flex;gap:calc(8px + 1.2vw);align-items:flex-end;padding-top:16px`}
      >
        <div style="flex:0 0 auto;width:calc(76px + 5vw)">
          <Judge />
        </div>
        <div style="flex:1 1 auto;min-width:0;padding-bottom:16px">
          <p style="margin:0 0 6px;font-size:17px">
            Small offenses. Full procedure.
          </p>
          <h1
            style={`${SLAB};margin:0;font-size:calc(24px + 2.1vw);line-height:1.1;letter-spacing:-0.01em`}
          >
            The Oat Milk Court
          </h1>
          <p style="margin:6px 0 0;font-size:18px" role="status">{line}</p>
        </div>
      </div>
    </header>
  ),
}));

/** The statistics of the court, in the form of the table on a carton. */
export const Facts = pattern((
  { tried, guilty, sealed, rules, owed, most }: PatternState<{
    tried: number;
    guilty: number;
    sealed: number;
    rules: number;
    owed: number;
    most: string;
  }>,
) => ({
  [UI]: (
    <section
      aria-label="Court facts"
      style="box-sizing:border-box;background:#ffffff;border:2px solid #111111;padding:8px 12px 12px;color:#111111;font-family:Helvetica Neue, Arial, sans-serif;font-size:15px;line-height:1.35"
    >
      <h2 style="margin:0;font-size:33px;line-height:1.1;font-weight:900;letter-spacing:-0.02em">
        Court Facts
      </h2>
      <p style="margin:2px 0 4px">Per office, per year of living together</p>
      <div style="border-top:9px solid #111111;padding:4px 0;display:flex;justify-content:space-between;gap:10px">
        <strong>Cases tried here</strong>
        <strong>{tried}</strong>
      </div>
      <div style="border-top:1px solid #111111;padding:4px 0 4px 14px;display:flex;justify-content:space-between;gap:10px">
        <span>of which guilty</span>
        <span>
          {tried === 0 ? "–" : `${Math.round(guilty * 100 / tried)}%`}
        </span>
      </div>
      <div style="border-top:1px solid #111111;padding:4px 0;display:flex;justify-content:space-between;gap:10px">
        <strong>Envelopes under seal</strong>
        <strong>{sealed}</strong>
      </div>
      <div style="border-top:1px solid #111111;padding:4px 0;display:flex;justify-content:space-between;gap:10px">
        <strong>Rules of law</strong>
        <strong>{rules}</strong>
      </div>
      <div style="border-top:1px solid #111111;padding:4px 0;display:flex;justify-content:space-between;gap:10px">
        <strong>Stakes still owed</strong>
        <strong>{owed}</strong>
      </div>
      <p style="margin:0;border-top:5px solid #111111;padding-top:6px">
        Contains:{" "}
        {most}. May contain traces of truth. Shake well before testifying.
      </p>
    </section>
  ),
}));

/** What the court can and cannot promise about sealed votes. */
export const Secrecy = pattern((
  { keepers }: PatternState<{ keepers: string }>,
) => ({
  [UI]: (
    <details style="font-size:15.5px;color:#33454f">
      <summary style="cursor:pointer;min-height:32px;font-weight:600">
        How sealed is an envelope?
      </summary>
      <p style="margin:4px 0 8px">
        No page and no command of this court shows a vote before all three are
        in. It does not show how many say guilty either. All three open in one
        step, and somebody who is not on the jury opens them.
      </p>
      <p style="margin:0 0 8px">
        Until then the votes lie on the server. An owner of this space, such as
        {" "}
        {keepers}, could read them by replacing the program of this court, and
        so could whoever runs the server. That is why a keeper is never on a
        jury.
      </p>
      <p style="margin:0 0 8px">
        A juror cannot change a vote once the envelopes are open. Whoever opened
        them can still undo that with a command, and the jury could then vote
        again. Everybody would see the case go back.
      </p>
      <p style="margin:0">
        The server draws the jury at the moment a case is filed. The page shows
        the lots when somebody other than the accuser breaks the seal.
      </p>
    </details>
  ),
}));

/** What the page shows before anybody has accused anybody. */
export const NoCase = pattern(({ may }: PatternState<{ may: boolean }>) => ({
  [UI]: (
    <div style="display:grid;gap:10px;justify-items:start">
      <h2 style={`${SLAB};margin:0;font-size:32px;line-height:1.1`}>
        Nothing is before the court.
      </h2>
      <p style="margin:0;max-width:46ch">
        This cannot last. Somebody put a carton back this morning, and it made
        no sound when it was lifted.
      </p>
      <p style={NOTE}>
        {may
          ? "Below are ten cases from another office, to show how it is done."
          : "Swear in to accuse somebody, or to judge."}
      </p>
    </div>
  ),
}));

/** The explanation above the law book. */
export const BookHead = pattern((
  { count }: PatternState<{ count: number }>,
) => ({
  [UI]: (
    <div style="margin-bottom:14px">
      <h2 style={`${H2};font-size:28px`}>The law so far</h2>
      <p style={`${NOTE};max-width:70ch;margin-top:4px`}>
        The first juror drawn who voted with the majority writes the rule. A
        later case can cite it. {count}{" "}
        rules are in force. The Fourth Floor is an invented office, and so is
        everybody in it.
      </p>
    </div>
  ),
}));

/** A round picture with the first letter of a name. */
export const Initial = pattern(({ name }: PatternState<{ name: string }>) => ({
  [UI]: (
    <span
      aria-label={name}
      role="img"
      style={`${SLAB};display:inline-grid;place-items:center;width:38px;height:38px;border-radius:50%;background:#1d3557;color:#fffaf0;font-size:19px`}
    >
      {name.slice(0, 1).toUpperCase()}
    </span>
  ),
}));

/** A heading over a slip in the side column. */
export const SideHead = pattern(({ text }: PatternState<{ text: string }>) => ({
  [UI]: <h2 style={`${SMALL};margin:0 0 10px`}>{text}</h2>,
}));
