/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * One flat: what is known about it, the five windows on which a person rates it,
 * and the friends beside their doorbells. It is a pattern of its own, because a
 * list inside another list cannot use the row around it.
 */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSession,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";

import { nameOf, type Person } from "../../people.ts";
import { grouped } from "./advert.ts";
import { average, type Flat, type Vote } from "./flat.ts";
import {
  bell,
  house,
  mark,
  original,
  pane,
  points,
  quiet,
  row,
  sign,
  small,
  stack,
} from "./styles.ts";

interface Input {
  flat: Flat;
  people: Person[];
  currency: string;

  /** Whether the viewer is one of the friends. */
  joined: boolean;
  rate: Verb<{ flat: Flat; stars: number }>;
  startAgain: Verb<{ flat: Flat }>;
  setGone: Verb<{ flat: Flat; gone: boolean }>;
  removeFlat: Verb<{ flat: Flat }>;

  /** Whether this tab shows the advertisement too. */
  more: PerSession<Default<boolean, false>>;
}

const showMore = handler<{ more: boolean }, Pick<Input, "more">>(
  ({ more }, s) => {
    s.more = more;
  },
);

/** Open ratings as "Ada 4, Ben 2". */
function asText(votes: readonly Vote[]): string {
  return votes.map((vote) => `${vote.name} ${vote.stars}`).join(", ");
}

export const House = pattern((s: PatternState<Input>, { viewer }) => {
  const flat = s.flat;
  const isOpen = flat.votes.length > 0;
  const canRate = s.joined && s.people.length > 1 && !isOpen && !flat.gone;
  const mine = flat.rated.includes(viewer) ? flat.mine : 0;
  const left = asText(
    flat.votes.filter((v) => !s.people.some((p) => p.principal === v.by)),
  );
  return {
    [UI]: (
      <article aria-label={flat.address} style={house(canRate && mine === 0)}>
        <h2 style={sign}>{flat.address}</h2>
        <div style="display:flex;flex-wrap:wrap;justify-content:space-between;align-items:baseline;gap:0.25rem 1rem">
          <span>
            {flat.rent === undefined
              ? "Rent not known"
              : `${s.currency}${grouped(flat.rent)} a month`}
          </span>
          {isOpen && (
            <strong
              role="note"
              aria-label="Average"
              style="font-size:1.375rem;white-space:nowrap"
            >
              {average(flat).toFixed(1)} of 5
            </strong>
          )}
        </div>

        {flat.gone && <p style={quiet}>This flat is gone.</p>}
        {!flat.gone && flat.good.length > 0 && (
          <div style={points}>
            <strong style={mark(true)}>+</strong>
            <span>{flat.good.join(" · ")}</span>
          </div>
        )}
        {!flat.gone && flat.bad.length > 0 && (
          <div style={points}>
            <strong style={mark(false)}>−</strong>
            <span>{flat.bad.join(" · ")}</span>
          </div>
        )}

        {canRate && (
          <div style={stack}>
            <div
              role="group"
              aria-label={`Your rating of ${flat.address}`}
              style="display:flex;gap:0.5rem"
            >
              {[1, 2, 3, 4, 5].map((stars) => (
                <button
                  type="button"
                  aria-label={`${stars} of 5 for ${flat.address}`}
                  aria-pressed={mine === stars}
                  style={pane(stars <= mine)}
                  onClick={() => s.rate({ flat, stars })}
                >
                  {stars}
                </button>
              ))}
            </div>
            <p style={quiet}>
              {mine > 0
                ? `Nobody else sees your ${mine} before everybody has rated.`
                : "Your rating. 5 is the best."}
            </p>
          </div>
        )}

        {!flat.gone && (
          <div>
            {s.people.map((person) => {
              const vote = flat.votes.find((v) => v.by === person.principal);
              const stars = vote?.stars ?? 0;
              const says = stars > 0
                ? `${stars} of 5`
                : isOpen
                ? "joined later"
                : flat.rated.includes(person.principal)
                ? "✉️ has rated"
                : "not yet";
              return (
                <div
                  role="group"
                  aria-label={`${nameOf(person)}: ${says}`}
                  style={bell}
                >
                  <span style="min-width:0;overflow-wrap:anywhere">
                    {nameOf(person)}
                  </span>
                  {stars === 0
                    ? <span style="white-space:nowrap">{says}</span>
                    : (
                      <span
                        aria-hidden="true"
                        style="display:flex;gap:0.1875rem"
                      >
                        {[1, 2, 3, 4, 5].map((n) => (
                          <span style={small(n <= stars)} />
                        ))}
                      </span>
                    )}
                </div>
              );
            })}
          </div>
        )}
        {left !== "" && <p style={quiet}>Has left since: {left}</p>}

        <div>
          <cf-button
            size="sm"
            variant="ghost"
            aria-label={`${s.more ? "Less" : "More"} about ${flat.address}`}
            onClick={() =>
              showMore(s)({ more: !s.more })}
          >
            {s.more ? "Less" : "More"}
          </cf-button>
        </div>
        {s.more && (
          <div style={stack}>
            {flat.before.length > 0 && (
              <p style={quiet}>The round before: {asText(flat.before)}</p>
            )}
            <p style={original}>{flat.advert}</p>
            {s.joined && (
              <div style={row}>
                {isOpen && !flat.gone && (
                  <cf-button
                    size="sm"
                    variant="outline"
                    onClick={() => s.startAgain({ flat })}
                  >
                    Everybody rates again
                  </cf-button>
                )}
                <cf-button
                  size="sm"
                  variant="outline"
                  aria-label={flat.gone ? "It is free again" : "It is gone"}
                  onClick={() =>
                    s.setGone({ flat, gone: !flat.gone })}
                >
                  {flat.gone ? "It is free again" : "It is gone"}
                </cf-button>
                {flat.gone && (
                  <cf-button
                    size="sm"
                    variant="ghost"
                    onClick={() => s.removeFlat({ flat })}
                  >
                    Remove it for good
                  </cf-button>
                )}
              </div>
            )}
          </div>
        )}
      </article>
    ),
  };
});
