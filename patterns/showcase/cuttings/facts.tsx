/** @jsxImportSource @commonfabric/pattern-language */

/** What the page reads out of the text of the family, one part at a time. */

import {
  pattern,
  type PatternState,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";

import { inWords } from "./dates.ts";
import {
  ALARM,
  CARD,
  H1,
  H2,
  LEAD,
  NOTE,
  plural,
  QUIET,
  WIDE,
} from "./look.ts";
import { called, descent } from "./plate.ts";
import {
  adviceOf,
  ancestors,
  endedOf,
  find,
  givers,
  nameOf,
  nth,
  pathOf,
  pestOf,
  relation,
  sinceOf,
  startedOf,
  townOf,
  warnedBy,
} from "./record.ts";
import type { Place } from "./schemas.ts";

/** Warns of insects that an ancestor had when this line was cut from it. */
export const Alarm = pattern((
  { line, mine }: PatternState<{ line: string; mine: string }>,
) => {
  const sick = warnedBy(line, mine);
  return {
    [UI]: (
      <div>
        {sick !== "" && (
          <div style={`${WIDE};padding-top:18px`}>
            <section role="alert" style={ALARM}>
              <h2 style={`${H2};color:#ffffff`}>
                Look under the leaves for {pestOf(sick)}.
              </h2>
              <p style="margin:6px 0 0">
                Seen on {called(sick)} since{" "}
                {inWords(sinceOf(sick))}. This line was cut from it after that.
                Keep the plant away from others, and wipe off what you find with
                a cotton bud and alcohol.
              </p>
            </section>
          </div>
        )}
      </div>
    ),
  };
});

/** Says what this plant is in the family. */
export const Head = pattern((
  { line, mine, title, alive, count }: PatternState<{
    /** The records of the ancestors and of this plant. */
    line: string;
    mine: string;
    title: string;
    alive: number;
    count: number;
  }>,
) => {
  const own = find(line, mine);
  const town = townOf(own);
  return {
    [UI]: (
      <header>
        <h1 style={H1}>{title}</h1>
        <p style={`${LEAD};margin-top:12px`}>
          {descent(ancestors(line, mine))}
        </p>
        <p style={`${LEAD};margin-top:4px`} role="status">
          {plural(alive, "living relative", "living relatives")} in{" "}
          {plural(count, "town", "towns")}.
        </p>
        <p style={`${NOTE};margin-top:10px`}>
          {mine === "" ? "Bought" : "Cut"} in {inWords(startedOf(own))}
          {town === "" ? "." : `, lives in ${town}.`}
          {endedOf(own) === "" ? "" : ` It died in ${inWords(endedOf(own))}.`}
          {pestOf(own) === "" ? "" : ` It has ${pestOf(own)}.`}
        </p>
      </header>
    ),
  };
});

/** Lists who could give the plant back after it has died. */
export const Givers = pattern((
  { places, text, mine, look }: PatternState<{
    places: Place[];
    text: string;
    mine: string;
    look: Verb<{ path: string }>;
  }>,
) => {
  const near = givers(text, mine);
  return {
    [UI]: (
      <div style={`${WIDE};padding-bottom:26px`}>
        <section style={CARD}>
          <h2 style={H2}>The same plant still lives with others</h2>
          <p style={`${NOTE};margin-top:4px`}>
            Every cutting is the plant it was taken from. These owners would
            give one back, the nearest first.
          </p>
          {places.map(({ n }) =>
            n < 5 && nth(near, n) !== "" && (
              <p style="margin:12px 0 0">
                <button
                  type="button"
                  onClick={() => look({ path: pathOf(nth(near, n)) })}
                  style={QUIET}
                >
                  {called(nth(near, n))}
                </button>{" "}
                {townOf(nth(near, n))}, the{" "}
                {relation(mine, pathOf(nth(near, n)))}
              </p>
            )
          )}
          {near === "" && (
            <p style="margin:12px 0 0">
              Nobody in the family gives cuttings at the moment.
            </p>
          )}
        </section>
      </div>
    ),
  };
});

/** Whose advice it is, as far as that owner shows it. */
function author(r: string): string {
  const name = nameOf(r);
  const town = townOf(r);
  return name !== "" && town !== "" ? `${name}, ${town}` : `${name}${town}`;
}

/** The paper tags that hang on every later cutting. */
export const Tags = pattern((
  { places, line, advice, title }: PatternState<{
    places: Place[];
    line: string;
    advice: string;
    title: string;
  }>,
) => ({
  [UI]: (
    <div style="display:grid;grid-template-columns:repeat(auto-fill, minmax(250px, 1fr));gap:16px;margin-top:14px">
      {places.map(({ n }) =>
        adviceOf(nth(line, n)) !== "" && (
          <section style="box-sizing:border-box;background:#ecd8b8;border-radius:26px 26px 6px 6px;padding:16px 20px 20px;text-align:center">
            <div style="box-sizing:border-box;width:20px;height:20px;border-radius:50%;background:#f5e9ea;border:4px solid #b98d57;margin:0 auto 10px" />
            <p style={LEAD}>{adviceOf(nth(line, n))}</p>
            <p style="margin:10px 0 0;color:#53391c">
              {author(nth(line, n))}
            </p>
          </section>
        )
      )}
      {advice !== "" && (
        <section style="box-sizing:border-box;background:#fffafa;border:1px solid #d9b9bf;border-radius:26px 26px 6px 6px;padding:16px 20px 20px;text-align:center">
          <div style="box-sizing:border-box;width:20px;height:20px;border-radius:50%;background:#f5e9ea;border:4px solid #b98d57;margin:0 auto 10px" />
          <p style={LEAD}>{advice}</p>
          <p style="margin:10px 0 0;color:#5b4a4f">From here on: {title}</p>
        </section>
      )}
    </div>
  ),
}));
