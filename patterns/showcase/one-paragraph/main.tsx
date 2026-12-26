/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * One paragraph, and the names of everybody who agrees to its exact words. A
 * signature belongs to the words that were on the screen of the person who
 * pressed. When other words get more names, they take the place of the old
 * ones, and each person sees what has changed since they agreed.
 */

import {
  isUnavailable,
  pattern,
  type PatternState,
  principalOf,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

import { ago, left } from "./calendar.ts";
import { Dog } from "./dog.tsx";
import {
  agree,
  askInvented,
  cancel,
  later,
  namesUnder,
  object,
  offer,
  open,
  setWhy,
  setWords,
  type State,
  turnTo,
  withdraw,
} from "./paragraph.ts";
import { INVENTED, invented } from "./neighbors.ts";
import {
  AGREE_BUTTON,
  BUTTON,
  FIELD,
  GROUP,
  LINE,
  LINES,
  LINK_BUTTON,
  OTHER,
  PAGE,
  QUIET,
  QUOTE,
  ROW,
  SERIF,
} from "./styles.ts";
import { change } from "./words.ts";

/** The hand in which a member signs, from the member's place in the list. */
function hand(place: number): string {
  const n = place % 4;
  if (n === 0) {
    return "font-family:'Bradley Hand','Segoe Print',cursive;font-size:23px";
  }
  if (n === 1) {
    return "font-family:'Snell Roundhand','Segoe Script',cursive;font-size:25px";
  }
  if (n === 2) {
    return "font-family:Noteworthy,'Ink Free',cursive;font-size:20px";
  }
  return "font-family:SignPainter,'Brush Script MT',cursive;font-size:27px";
}

/** The ink of a sentence. It gets darker with each name. */
function ink(names: number, everybody: number): string {
  if (names >= everybody) return "#0d1c5c";
  if (names * 4 >= everybody * 3) return "#2f417f";
  return names * 2 >= everybody ? "#4d5b8a" : "#66708c";
}

export default pattern((s: PatternState<State>, { viewer, utcDay }) => {
  const card = s.profile === undefined || isUnavailable(s.profile.profile)
    ? undefined
    : s.profile.profile;
  const known = card !== undefined &&
    principalOf(card.principal, "represents-principal") === viewer;
  const member = s.neighbors.includes(viewer);
  const everybody = INVENTED + s.neighbors.length;
  const paragraph = s.wordings.filter((w) => w.stands).toSorted((a, b) =>
    a.place - b.place
  );
  const mine = s.signatures.filter((g) => g.by === viewer);
  const unsigned = paragraph.filter((w) => !mine.some((g) => g.wording === w));
  const next = unsigned.find((w) =>
    mine.some((g) =>
      g.wording.place === w.place && g.wording.since > 0
    )
  ) ?? unsigned.at(0) ?? paragraph.at(0);
  const place = s.open !== 0 ? s.open : next === undefined ? 1 : next.place;
  const shown = paragraph.find((w) => w.place === place);
  const have = shown === undefined ? 0 : namesUnder(shown, s.signatures);
  const signed = shown !== undefined &&
    mine.some((g) => g.wording === shown);
  const before = mine.findLast((g) =>
    g.wording.place === place && !g.wording.stands && g.wording.since > 0
  );
  const here = s.wordings.filter((w) => w.place === place);
  const signing = here.filter((w) => w.stands).flatMap((w) => w.printed);
  const moved = here.filter((w) => !w.stands && w.since > 0).flatMap((w) =>
    w.printed
  ).filter((name) => !signing.includes(name));
  const silent = invented().filter((name) =>
    !here.some((w) => w.printed.includes(name))
  );
  const thinking = s.pauses.filter((p) => p.place === place);
  const quiet = s.neighbors.filter((one) =>
    !thinking.some((p) => p.by === one) &&
    !s.signatures.some((g) => g.wording.place === place && g.by === one)
  ).length;
  const collected = s.signatures.filter((g) => g.wording.stands).length +
    paragraph.reduce((sum, w) => sum + w.printed.length, 0);
  const done = paragraph.length > 0 &&
    collected === everybody * paragraph.length;
  return {
    wordings: s.wordings,
    signatures: s.signatures,
    pauses: s.pauses,
    done,
    /** The paragraph and its names in plain text, for a program that reads. */
    paragraph: paragraph.map((w) => w.text).join(" "),
    signed: s.signatures.map((g) => `${g.wording.place}. ${g.name}: ${g.words}`)
      .join("\n"),
    open: open(s),
    turnTo: turnTo(s),
    agree: agree(s),
    withdraw: withdraw(s),
    object: object(s),
    offer: offer(s),
    later: later(s),
    askInvented: askInvented(s),
    [TITLE]: "Dogs in the courtyard",
    [UI]: (
      <div style={PAGE}>
        <div style="box-sizing:border-box;max-width:1260px;margin:0 auto;padding:26px 24px 80px">
          <div style="display:flex;flex-wrap:wrap;gap:4px 28px;align-items:baseline;justify-content:space-between;margin:0 0 8px">
            <h1 style="margin:0;font-size:19px;line-height:26px;font-weight:600">
              {"Dogs in the courtyard of Kastanienhof\u00a04"}
            </h1>
            <p style="margin:0">
              All {everybody} of us have to agree by 15 March. {left(utcDay)}.
            </p>
          </div>
          <Dog
            part={paragraph.length === 0
              ? 0
              : Math.round(100 * collected / (everybody * paragraph.length))}
          />
          <p style={`${QUIET};margin:8px 0 0`}>
            {done
              ? "Everybody has signed every sentence. The gate is open."
              : `${collected} of ${
                everybody * paragraph.length
              } names. The gate opens when every sentence has all ${everybody}.`}
          </p>

          <div style="display:flex;flex-wrap:wrap;gap:44px 60px;align-items:flex-start;margin:34px 0 0">
            <div style="flex:1 1 560px;min-width:0">
              <p
                role="group"
                aria-label="The paragraph"
                style={`${SERIF};margin:0;font-size:calc(23px + 1.35vw);line-height:1.42;letter-spacing:-0.005em`}
              >
                {paragraph.map((w) => {
                  const before = mine.some((g) => g.wording === w)
                    ? undefined
                    : mine.findLast((g) =>
                      g.wording.place === w.place && g.wording.since > 0
                    );
                  const parts = change(
                    before === undefined ? w.text : before.words,
                    w.text,
                  );
                  const names = namesUnder(w, s.signatures);
                  return (
                    <span>
                      <button
                        type="button"
                        aria-label={`Sentence ${w.place}: ${w.text} ${names} of ${everybody} agree.`}
                        aria-pressed={w.place === place}
                        onClick={() => turnTo(s)({ place: w.place })}
                        style={`min-width:30px;height:30px;margin:0 9px 0 0;padding:0;border:2px solid #1d3a9e;border-radius:15px;background-color:${
                          w.place === place ? "#1d3a9e" : "#ffffff"
                        };color:${
                          w.place === place ? "#ffffff" : "#1d3a9e"
                        };font-family:'Avenir Next','Segoe UI',Roboto,sans-serif;font-size:15px;line-height:20px;font-weight:600;vertical-align:0.2em;cursor:pointer`}
                      >
                        {w.place}
                      </button>
                      <span
                        onClick={() => turnTo(s)({ place: w.place })}
                        style={`padding:0 0 1px;border-bottom:3px solid ${
                          w.place === place ? "#8fa0d6" : "transparent"
                        };color:${
                          ink(names, everybody)
                        };transition:color 900ms;cursor:pointer`}
                      >
                        {parts.head}{" "}
                        <span style="background-color:#fbf27a;color:#1b2333">
                          {parts.come}
                        </span>{" "}
                        {parts.tail}
                      </span>
                      <span style="margin:0 16px 0 10px;font-family:'Avenir Next','Segoe UI',Roboto,sans-serif;font-size:15px;white-space:nowrap;color:#4d5870">
                        {names === everybody ? "all" : names} of {everybody}
                      </span>
                    </span>
                  );
                })}
              </p>
              <p style={`${QUIET};margin:26px 0 0;max-width:560px`}>
                The words with the most names are in the paragraph. The more of
                us agree, the darker their ink. Yellow words are new since you
                agreed.
              </p>
            </div>

            <div style="flex:1 1 380px;min-width:0">
              <section aria-label={`Sentence ${place}`}>
                <h2 style="margin:0 0 10px;font-size:22px;line-height:29px;font-weight:600">
                  {done
                    ? "All of us agreed to these words."
                    : signed
                    ? "You agreed to exactly these words."
                    : before !== undefined
                    ? "The words changed after you agreed."
                    : mine.some((g) => g.wording.place === place)
                    ? "You would accept other words."
                    : "Can you agree to exactly these words?"}
                </h2>
                {!signed && before !== undefined && shown !== undefined && (
                  <p style="margin:0 0 10px;color:#4d5870">
                    You signed {ago(before.day, utcDay)}:{" "}
                    {change(shown.text, before.words).head}{" "}
                    <strong style="color:#a4281b;text-decoration:line-through">
                      {change(shown.text, before.words).come}
                    </strong>{" "}
                    {change(shown.text, before.words).tail}
                  </p>
                )}
                {!(member && known) && (
                  <p style="margin:0 0 10px">
                    {member
                      ? "A signature needs a name. Make a profile on your home page, then come back."
                      : "You can read along. Only the members of the house sign."}
                  </p>
                )}
                {member && known && s.writing && (
                  <div style="margin:0 0 20px;padding:0 0 18px;border-bottom:1px solid #b9c3da">
                    <label style="display:block;font-weight:600">
                      Change the words until you could agree
                      <textarea
                        aria-label="Change the words until you could agree"
                        rows={3}
                        value={s.words}
                        onChange={setWords(s)}
                        style={FIELD}
                      />
                    </label>
                    <label style="display:block;margin:12px 0 0;font-weight:600">
                      Why, if you want to say
                      <input
                        aria-label="Why, if you want to say"
                        value={s.why}
                        onChange={setWhy(s)}
                        style={FIELD}
                      />
                    </label>
                    <div style={ROW}>
                      <button
                        type="button"
                        data-ui-pattern="Paragraph"
                        data-ui-event-integrity="Paragraph"
                        data-ui-action="Offer"
                        data-pending-group="offer"
                        data-pending-text="Signing …"
                        discloses={[s.words, s.why]}
                        onClick={() => offer(s)({ words: s.words, why: s.why })}
                        style={AGREE_BUTTON}
                      >
                        Sign and offer these words
                      </button>
                      <button
                        type="button"
                        onClick={cancel(s)}
                        style={LINK_BUTTON}
                      >
                        Never mind
                      </button>
                      <span data-pending-output="offer" />
                    </div>
                  </div>
                )}

                {
                  /* All words for this sentence stay in one list. A press on
                    words that lose their place then still counts for them. */
                }
                {here.toSorted((a, b) =>
                  (b.stands ? 1 : 0) - (a.stands ? 1 : 0)
                ).map((w) => {
                  const people = s.signatures.filter((g) => g.wording === w);
                  const names = w.printed.length + people.length;
                  const short = have + 1 - names;
                  return (
                    <div
                      style={`padding:${
                        w.stands ? "0 0 26px" : "14px 0 16px"
                      };border-top:${w.stands ? "0" : "1px"} solid #b9c3da`}
                    >
                      {!w.stands && (
                        <p style="margin:0 0 6px">
                          {w.why === ""
                            ? "Other words for this sentence:"
                            : `${w.author}: “${w.why}”`}
                        </p>
                      )}
                      {(!member || !known || done) && (
                        <p style={`${w.stands ? QUOTE : OTHER}`}>{w.text}</p>
                      )}
                      {member && known && !done &&
                        people.some((g) => g.by === viewer) && (
                        <div>
                          <p style={`${w.stands ? QUOTE : OTHER}`}>{w.text}</p>
                          <button
                            type="button"
                            aria-label={w.stands
                              ? "Take my name off"
                              : `Take my name off other words: ${w.text}`}
                            data-ui-pattern="Paragraph"
                            data-ui-event-integrity="Paragraph"
                            data-ui-action="TakeOff"
                            data-pending-group="sign"
                            data-pending-text="Taking your name off …"
                            discloses={[w.text]}
                            onClick={() => withdraw(s)({ wording: w })}
                            style={LINK_BUTTON}
                          >
                            Take my name off
                          </button>
                        </div>
                      )}
                      {member && known && !done &&
                        !people.some((g) => g.by === viewer) && (
                        <div>
                          <p style={`${w.stands ? QUOTE : OTHER}`}>{w.text}</p>
                          <div style={ROW}>
                            <button
                              type="button"
                              aria-label={w.stands
                                ? "Agree to these words"
                                : `Sign other words: ${w.text}`}
                              data-ui-pattern="Paragraph"
                              data-ui-event-integrity="Paragraph"
                              data-ui-action="Agree"
                              data-pending-group="sign"
                              data-pending-text="Signing …"
                              discloses={[w.text]}
                              onClick={() =>
                                agree(s)({ wording: w, words: w.text })}
                              style={`${w.stands ? AGREE_BUTTON : BUTTON}`}
                            >
                              {w.stands
                                ? "Agree to these words"
                                : "I would sign this too"}
                            </button>
                            {w.stands && !s.writing && (
                              <button
                                type="button"
                                onClick={() =>
                                  object(s)({ place: w.place, words: w.text })}
                                style={BUTTON}
                              >
                                I cannot agree
                              </button>
                            )}
                            {w.stands && !s.pauses.some((p) =>
                              p.place === place && p.by === viewer
                            ) && (
                              <button
                                type="button"
                                data-pending-group="sign"
                                data-pending-text="Telling the others …"
                                onClick={() => later(s)({ place: w.place })}
                                style={LINK_BUTTON}
                              >
                                Decide later
                              </button>
                            )}
                          </div>
                        </div>
                      )}
                      {!w.stands && (
                        <p style={`${QUIET};margin:8px 0 0`}>
                          {names} would sign this: {[
                            ...people.map((g) =>
                              g.name
                            ),
                            ...w.printed,
                          ]
                            .join(", ")}. {done
                            ? `It needs all ${everybody} to replace the signed words.`
                            : short === 1
                            ? "One more name, and it is in the paragraph."
                            : `${short} more names, and it is in the paragraph.`}
                        </p>
                      )}
                    </div>
                  );
                })}
                <p
                  role="status"
                  style="min-height:25px;margin:6px 0 0"
                >
                  <span data-pending-output="sign" />
                </p>

                <h3 style={GROUP}>Agreed to exactly these words: {have}</h3>
                <ul style={LINES}>
                  {s.signatures.filter((g) =>
                    g.wording.place === place && g.wording.stands
                  ).map((g) => (
                    <li
                      style={`${LINE};padding-top:5px;color:#1d3a9e;${
                        hand(s.neighbors.indexOf(g.by))
                      }`}
                    >
                      {g.name}
                    </li>
                  ))}
                  {[
                    0,
                    1,
                    2,
                    3,
                    4,
                    5,
                    6,
                    7,
                    8,
                    9,
                    10,
                    11,
                    12,
                    13,
                    14,
                    15,
                    16,
                    17,
                  ]
                    .map((k) => {
                      const name = signing.at(k);
                      return name === undefined
                        ? null
                        : <li style={LINE}>{name}</li>;
                    })}
                </ul>
                {s.signatures.filter((g) =>
                          g.wording.place === place && !g.wording.stands &&
                          g.wording.since > 0 &&
                          !s.signatures.some((h) =>
                            h.wording.place === place && h.wording.stands &&
                            h.by === g.by
                          )
                        ).length + moved.length > 0 && (
                  <div>
                    <h3 style={GROUP}>Agreed to earlier words</h3>
                    <ul style={LINES}>
                      {s.signatures.filter((g) =>
                        g.wording.place === place && !g.wording.stands &&
                        g.wording.since > 0 &&
                        !s.signatures.some((h) =>
                          h.wording.place === place && h.wording.stands &&
                          h.by === g.by
                        )
                      ).map((g) => (
                        <li
                          style={`${LINE};padding-top:5px;color:#5b6b9e;text-decoration:line-through;${
                            hand(s.neighbors.indexOf(g.by))
                          }`}
                        >
                          {g.name}
                        </li>
                      ))}
                    </ul>
                    {moved.length > 0 && (
                      <p style="margin:8px 0 0;color:#4d5870">
                        {moved.join(", ")}
                      </p>
                    )}
                  </div>
                )}
                {silent.length + thinking.length + quiet > 0 && (
                  <p style="margin:22px 0 0">
                    {thinking.length === 0
                      ? ""
                      : `Thinking about it: ${
                        thinking.map((p) => p.name).join(", ")
                      }. `}
                    {silent.length === 0
                      ? ""
                      : `No answer yet: ${silent.join(", ")}. `}
                    {quiet === 0
                      ? ""
                      : `${quiet} real ${
                        quiet === 1
                          ? "member has not answered."
                          : "members have not answered."
                      }`}
                  </p>
                )}
                <p style={`${QUIET};margin:22px 0 0`}>
                  Handwriting in blue is a signature: that person read these
                  words here and pressed the button. No program can sign for
                  anybody. The {INVENTED}{" "}
                  printed names are invented for this example.
                </p>
                {member && silent.length + moved.length > 0 && (
                  <button
                    type="button"
                    data-pending-group="invented"
                    data-pending-text="They are reading …"
                    onClick={() => askInvented(s)({ place })}
                    style={LINK_BUTTON}
                  >
                    Let six more invented neighbors agree
                  </button>
                )}
                <span data-pending-output="invented" />
              </section>
            </div>
          </div>
        </div>
      </div>
    ),
  };
});
