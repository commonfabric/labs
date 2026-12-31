/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * Two Sleeves: two people in different places each knit one sleeve of the same
 * sweater from one color chart. They appear by the names in their own profiles.
 *
 * The chart, notes and changes are shared. Each knitter has their own round and
 * their own stitch counts. When one of them knits a mistake that the other has
 * not reached, the other decides whether to repeat it.
 */

import {
  isUnavailable,
  myRole,
  pattern,
  type PatternState,
  principalOf,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

import { Changes } from "./changes.tsx";
import { ROUNDS } from "./chart.ts";
import {
  ChartRow,
  NearRound,
  NearSlip,
  SleeveShape,
  SleeveSlip,
  TwoWays,
} from "./fabric.tsx";
import {
  addNote,
  answerSlip,
  finishRound,
  leave,
  look,
  markSlip,
  noteHere,
  pick,
  removeNote,
  removeSlip,
  setGauge,
  sit,
  startAnother,
  takeBack,
  tellSlip,
  turn,
} from "./handlers.ts";
import {
  appliesTo,
  isIncrease,
  period,
  REPEAT,
  rowsFrom,
  stitchesIn,
} from "./knitting.ts";
import { Knitter } from "./knitter.tsx";
import { axisLabel, drawingSize, flag, GUTTER, nearPlace } from "./layout.ts";
import { Picked } from "./picked.tsx";
import { RoundText } from "./round-text.tsx";
import type { Side } from "./schemas.ts";
import { Seating } from "./seating.tsx";
import type { State } from "./state.ts";
import { Strip } from "./strip.tsx";
import { Sweaters } from "./sweaters.tsx";
import {
  answerStyle,
  BUTTON,
  CHANGE_REMARK,
  DONE_BUTTON,
  ENTRY,
  ENTRY_TITLE,
  HEADING,
  MUTED,
  OPEN_REMARK,
  PAGE,
  PANEL,
  QUIET_BUTTON,
  REMARK,
  STEP_BUTTON,
  STITCH_BUTTON,
  TURN_BUTTON,
} from "./styles.ts";
import {
  answerWords,
  changePlace,
  pickedWords,
  progressWords,
  roundsAway,
  shownCounts,
  shownYarns,
  whatChanged,
} from "./wording.ts";
import { paint, paintRows } from "./yarn.ts";

/** One sweater, seen by the person at this screen. */
export default pattern((s: PatternState<State>, { viewer }) => {
  const { rounds, sleeves, seats, slips, notes, sweaters } = s;
  const mine = seats.find((seat) => seat.principal === viewer)?.side;
  const seated = mine !== undefined;
  const role = myRole();
  const choosing = !seated && (role === "owner" || role === "writer");
  const profile = s.profile === undefined || isUnavailable(s.profile.profile)
    ? undefined
    : s.profile.profile;
  /** The name in the viewer's own profile. Someone else's profile gives none. */
  const ownName = profile !== undefined &&
      principalOf(profile.principal, "represents-principal") === viewer
    ? profile.displayName.trim()
    : "";

  const left = sleeves.find((sleeve) => sleeve.side === "left");
  const right = sleeves.find((sleeve) => sleeve.side === "right");
  const leftDone = left?.done ?? 0;
  const rightDone = right?.done ?? 0;
  const leftGauge = left?.gauge ?? 24;
  const rightGauge = right?.gauge ?? 24;
  const leftSize = drawingSize(leftGauge);
  const rightSize = drawingSize(rightGauge);
  const complete = leftDone === ROUNDS && rightDone === ROUNDS;

  // Someone without a sleeve watches the left one.
  const side: Side = mine ?? "left";
  const done = side === "left" ? leftDone : rightDone;
  const gauge = side === "left" ? leftGauge : rightGauge;

  /** Every round's repeat in order, twelve letters each. */
  const chart = rounds.toSorted((a, b) => a.number - b.number)
    .reduce((text: string, round) => text + round.repeat, "");

  // The round in view follows the sleeve until the viewer opens another one.
  const next = Math.min(done + 1, ROUNDS);
  const focus = s.looking ?? next;
  const round = rounds.find((row) => row.number === focus);
  const repeat = round?.repeat ?? "wwwwwwwwwwww";
  const size = stitchesIn(gauge, focus);
  const plain = period(repeat) === 1;
  const center = s.aside * REPEAT;
  /** The number of the rightmost stitch in the strip. */
  const firstShown = size / 2 - center - 11;
  const change = slips.find((slip) =>
    slip.round === focus && appliesTo(slip, side)
  );
  const picking = s.pickedFirst > 0;
  const markable = seated && focus <= next && !plain && change?.side !== side;

  const ahead = slips.filter((slip) =>
    slip.side !== side && slip.answer !== "family" && slip.round > done
  ).toSorted((a, b) => a.round - b.round);

  const goTo = look(s);
  const turnTo = turn(s);
  const choose = pick(s);
  const take = sit(s);
  const standUp = leave(s);
  const finish = finishRound(s);
  const undo = takeBack(s);
  const mark = markSlip(s);
  const unmark = removeSlip(s);
  const decide = answerSlip(s);
  const pin = noteHere(s);
  const tell = tellSlip(s);
  const forget = removeNote(s);
  const begin = startAnother(s);

  return {
    wearer: s.wearer,
    sleeves,
    slips,
    notes,
    sweaters,
    mine,
    ahead,
    complete,
    sit: take,
    leave: standUp,
    finishRound: finish,
    takeBack: undo,
    markSlip: mark,
    tellSlip: tell,
    removeSlip: unmark,
    answerSlip: decide,
    addNote: addNote(s),
    removeNote: forget,
    startAnother: begin,
    setGauge: setGauge(s),
    look: goTo,
    turn: turnTo,
    [TITLE]: `${s.wearer}'s sweater`,
    [UI]: (
      <div style={PAGE}>
        <div style="max-width: 1240px; margin: 0 auto">
          <header style="margin: 0 0 18px">
            <h1 style="margin: 0; font-size: 30px; line-height: 1.15; font-weight: 700">
              {s.wearer}'s sweater
            </h1>
            <p style="margin: 4px 0 0; color: #44586b">
              Two sleeves, one chart. {progressWords(leftDone, rightDone)}
            </p>
          </header>

          <div style="display: flex; flex-direction: row-reverse; flex-wrap: wrap; gap: 28px 32px; align-items: flex-start">
            <div style="flex: 1 1 440px; min-width: 0">
              <Seating
                side={side}
                seated={seated}
                choosing={choosing}
                sleeves={sleeves}
                name={ownName}
                sit={take}
              />

              {complete && (
                <section style={`${PANEL};margin:0 0 16px`}>
                  <h2 style={HEADING}>Both sleeves are finished</h2>
                  <p style="margin: 0 0 12px">
                    The chart now holds the sweater you made. Changes on both
                    sleeves stay for the next one.
                  </p>
                  {seated && (
                    <cf-message-input
                      aria-label="Who is the next sweater for"
                      placeholder="Who is the next sweater for?"
                      buttonText="Start another"
                      oncf-send={(event) => begin({ message: event.message })}
                    />
                  )}
                </section>
              )}

              <section aria-label="The round to knit" style={PANEL}>
                <div style="display: flex; align-items: center; gap: 12px">
                  <button
                    type="button"
                    aria-label="One round down"
                    style={STEP_BUTTON}
                    data-pending-group="round"
                    data-pending-text={`${Math.max(1, focus - 1)}`}
                    onClick={() => goTo({ round: Math.max(1, focus - 1) })}
                  >
                    ↓
                  </button>
                  <div style="flex: 1 1 0; min-width: 0; text-align: center">
                    <p style="margin: 0; font-size: 34px; line-height: 1.1; font-weight: 700; font-variant-numeric: tabular-nums">
                      Round <span data-pending-output="round">{focus}</span>
                    </p>
                    <p style={MUTED}>{round?.band ?? ""}, {size} stitches</p>
                  </div>
                  <button
                    type="button"
                    aria-label="One round up"
                    style={STEP_BUTTON}
                    data-pending-group="round"
                    data-pending-text={`${Math.min(ROUNDS, focus + 1)}`}
                    onClick={() => goTo({ round: Math.min(ROUNDS, focus + 1) })}
                  >
                    ↑
                  </button>
                </div>

                <div style="position: relative; margin: 14px 0 0">
                  <div style="margin: 0 31px 0 0; display: flex; justify-content: center; overflow: hidden; border-radius: 8px; background-color: #c9d3d9">
                    <div style="position: relative; flex: none; width: 600px; height: 220px">
                      {rounds.filter((row) => Math.abs(row.number - focus) <= 4)
                        .map((row) => (
                          <NearRound
                            paint={paint(row.repeat)}
                            knitted={row.number <= done}
                            place={nearPlace(row.number - focus)}
                          />
                        ))}
                      {slips.filter((slip) =>
                        slip.round !== focus &&
                        Math.abs(slip.round - focus) <= 4 &&
                        appliesTo(slip, side)
                      ).map((slip) => (
                        <NearSlip
                          place={nearPlace(slip.round - focus)}
                          from={slip.from}
                          to={slip.to}
                          center={center}
                          yarns={slip.yarns}
                          charted={slip.charted}
                        />
                      ))}
                    </div>
                  </div>
                  <Strip
                    round={focus}
                    size={size}
                    first={firstShown}
                    yarns={shownYarns(
                      repeat,
                      center,
                      change?.from ?? 0,
                      change?.yarns ?? "",
                    )}
                    counts={shownCounts(size, repeat)}
                    span={period(repeat)}
                    pickedFirst={s.pickedFirst}
                    pickedLast={s.pickedLast}
                  />
                  <div style="position: absolute; top: 0; bottom: 0; left: 0; right: 31px; display: flex; justify-content: center; overflow: hidden">
                    <div style="position: relative; flex: none; width: 600px; height: 220px">
                      <div
                        role="group"
                        aria-label={`Stitches of round ${focus}, in knitting order`}
                        style="position: absolute; left: 0; bottom: 87px; display: flex; flex-direction: row-reverse"
                      >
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
                          18,
                          19,
                          20,
                          21,
                          22,
                          23,
                          24,
                        ].map((i) => (
                          <button
                            type="button"
                            disabled={!markable}
                            aria-label={`Stitch ${firstShown + i}`}
                            style={STITCH_BUTTON}
                            onClick={() => choose({ stitch: firstShown + i })}
                          />
                        ))}
                      </div>
                    </div>
                  </div>
                </div>
                <div style="display: flex; align-items: center; justify-content: space-between; margin: 2px 31px 6px 0; font-size: 14px; color: #44586b">
                  <button
                    type="button"
                    aria-label="Twelve stitches further along"
                    style={TURN_BUTTON}
                    onClick={() => turnTo({ aside: s.aside - 1 })}
                  >
                    ‹ 12
                  </button>
                  <span style="text-align: center">
                    ← right to left, <br />around stitch {firstShown + 12}
                  </span>
                  <button
                    type="button"
                    aria-label="Twelve stitches back"
                    style={TURN_BUTTON}
                    onClick={() => turnTo({ aside: s.aside + 1 })}
                  >
                    12 ›
                  </button>
                </div>

                {isIncrease(gauge, focus) && (
                  <p style="margin: 0 0 8px; font-size: 17px; font-weight: 700">
                    Increase: one new stitch at the start of this round and one
                    at the end.
                  </p>
                )}
                <RoundText size={size} repeat={repeat} />

                {slips.filter((slip) =>
                  slip.round === focus && appliesTo(slip, side)
                ).map((slip) => (
                  <div>
                    <p style={CHANGE_REMARK}>
                      <strong>
                        Change on {changePlace(size, slip.from, slip.to)}:
                      </strong>{" "}
                      {whatChanged(slip.yarns, slip.charted)}.
                    </p>
                    {slip.side === mine && slip.answer !== "family" &&
                      slip.story === "" && (
                      <div style="margin: 10px 0 0">
                        <cf-message-input
                          aria-label="What happened"
                          placeholder="What happened?"
                          buttonText="Tell"
                          oncf-send={(event) =>
                            tell({ message: event.message })}
                        />
                      </div>
                    )}
                  </div>
                ))}
                {seated && focus > done && slips.filter((slip) =>
                  slip.round === focus && slip.side !== side &&
                  slip.answer === "open"
                ).map((slip) => (
                  <p style={OPEN_REMARK}>
                    {slip.by} knit a mistake in round{" "}
                    {slip.round}. Decide below whether you knit it too.
                  </p>
                ))}
                {notes.filter((note) => note.round === focus).map((note) => (
                  <p style={REMARK}>
                    <strong>{note.by}:</strong> {note.text}
                  </p>
                ))}
                {notes.filter((note) =>
                  note.round > focus && note.round <= focus + 5
                ).map((note) => (
                  <p style="margin: 10px 0 0; font-size: 15px; color: #44586b">
                    Note ahead, round {note.round}: {note.text}
                  </p>
                ))}

                {picking && (
                  <Picked
                    round={focus}
                    first={s.pickedFirst}
                    last={s.pickedLast}
                    used={pickedWords(
                      repeat,
                      size,
                      s.pickedFirst,
                      s.pickedLast,
                    )}
                    side={side}
                    sleeves={sleeves}
                    mark={mark}
                    pick={choose}
                  />
                )}

                <div style="margin: 16px 0 0">
                  {seated && focus === next && done < ROUNDS && !picking && (
                    <button
                      type="button"
                      style={DONE_BUTTON}
                      data-pending-group="round"
                      data-pending-text={`${Math.min(next + 1, ROUNDS)}`}
                      onClick={() => finish({ round: next })}
                    >
                      Round {next} done
                    </button>
                  )}
                  {focus !== next && (
                    <button
                      type="button"
                      style={BUTTON}
                      onClick={() => goTo({ round: 0 })}
                    >
                      Back to round {next}
                    </button>
                  )}
                  <div style="display: flex; flex-wrap: wrap; justify-content: space-between; align-items: center; gap: 0 12px; margin: 4px 0 0">
                    {seated && focus === next && done > 0 && !picking && (
                      <button
                        type="button"
                        style={QUIET_BUTTON}
                        data-pending-group="round"
                        data-pending-text={`${done}`}
                        onClick={() => undo({ round: done })}
                      >
                        Take back round {done}
                      </button>
                    )}
                    {markable && !picking && (
                      <span style="font-size: 15px; color: #44586b">
                        Wrong color? Tap the stitch.
                      </span>
                    )}
                  </div>
                </div>
              </section>

              {seated && ahead.map((slip) => (
                <section
                  aria-label={`Decide about round ${slip.round}`}
                  style={`${PANEL};margin:20px 0 0`}
                >
                  <h2 style={HEADING}>
                    {slip.by} knit {whatChanged(slip.yarns, slip.charted)}{" "}
                    in round {slip.round}
                  </h2>
                  {slip.story !== "" && (
                    <p style="margin: 0 0 6px; font-size: 17px">
                      “{slip.story}”
                    </p>
                  )}
                  <p style="margin: 0 0 12px">
                    {roundsAway(done, slip.round)}{" "}
                    <span data-pending-output={`round ${slip.round}`}>
                      {answerWords(slip.answer)}
                    </span>
                  </p>
                  <TwoWays
                    paint={paintRows(rowsFrom(chart, slip.round - 2, 5))}
                    from={slip.from}
                    to={slip.to}
                    yarns={slip.yarns}
                    charted={slip.charted}
                  />
                  <div style="display: flex; gap: 12px; margin: 10px 0 0">
                    <button
                      type="button"
                      aria-pressed={slip.answer === "same"}
                      style={answerStyle(slip.answer === "same")}
                      data-pending-group={`round ${slip.round}`}
                      data-pending-text={answerWords("same")}
                      onClick={() => decide({ slip, answer: "same" })}
                    >
                      Like theirs, so the sleeves match
                    </button>
                    <button
                      type="button"
                      aria-pressed={slip.answer === "chart"}
                      style={answerStyle(slip.answer === "chart")}
                      data-pending-group={`round ${slip.round}`}
                      data-pending-text={answerWords("chart")}
                      onClick={() => decide({ slip, answer: "chart" })}
                    >
                      Like the chart
                    </button>
                  </div>
                </section>
              ))}
            </div>

            <div style="flex: 1 1 640px; min-width: 0">
              <section
                aria-label="Both sleeves"
                style="padding: 0 calc(10px + 2.6vw)"
              >
                <div style={`display:flex;gap:${GUTTER};margin:0 0 14px`}>
                  {sleeves.map((sleeve) => (
                    <Knitter
                      side={sleeve.side}
                      name={sleeve.knitter}
                      own={sleeve.side === mine}
                      example={sleeve.example}
                      done={sleeve.done}
                    />
                  ))}
                </div>
                <div style="position: relative; margin: 0 0 11%">
                  <div style="display: flex; flex-direction: column-reverse">
                    {rounds.toSorted((a, b) => a.number - b.number)
                      .map((round) => (
                        <ChartRow
                          paint={paint(round.repeat)}
                          left={leftSize}
                          right={rightSize}
                        />
                      ))}
                  </div>
                  {sleeves.map((sleeve) => (
                    <SleeveShape
                      side={sleeve.side}
                      done={sleeve.done}
                    />
                  ))}
                  {slips.map((slip) => (
                    <SleeveSlip
                      round={slip.round}
                      side={slip.side}
                      from={slip.from}
                      to={slip.to}
                      yarns={slip.yarns}
                      shared={slip.answer === "same" ||
                        slip.answer === "family"}
                      leftGauge={leftGauge}
                      leftDone={leftDone}
                      rightGauge={rightGauge}
                      rightDone={rightDone}
                    />
                  ))}
                  {[10, 20, 30, 40, 50, 60, 70, 80, 90, 100].map((n) => (
                    <span style={axisLabel(n)}>{n}</span>
                  ))}
                  {notes.map((note) => (
                    <button
                      type="button"
                      aria-label={`Note on round ${note.round}`}
                      style={flag(note.side, note.round, "note")}
                      onClick={() => goTo({ round: note.round })}
                    >
                      {note.round}
                    </button>
                  ))}
                  {slips.map((slip) => (
                    <button
                      type="button"
                      aria-label={`Change in round ${slip.round}`}
                      style={flag(
                        slip.side,
                        slip.round,
                        slip.answer === "open" ? "open" : "settled",
                      )}
                      onClick={() => goTo({ round: slip.round })}
                    >
                      {slip.round}
                    </button>
                  ))}
                </div>
              </section>
              <div style="display: flex; flex-wrap: wrap; gap: 32px 40px; margin: 40px 0 0">
                <div style="flex: 1 1 250px; min-width: 0">
                  <Changes
                    slips={slips}
                    seated={seated}
                    side={side}
                    across={side === "left" ? rightDone : leftDone}
                    look={goTo}
                    removeSlip={unmark}
                  />
                </div>

                <section style="flex: 1 1 250px; min-width: 0">
                  <h2 style={HEADING}>Notes on the chart</h2>
                  {seated && (
                    <div style="padding: 0 0 16px">
                      <cf-message-input
                        aria-label="New note"
                        placeholder={`A note for round ${focus}`}
                        buttonText="Pin it"
                        oncf-send={(event) => pin({ message: event.message })}
                      />
                    </div>
                  )}
                  {notes.toSorted((a, b) => b.round - a.round).map((note) => (
                    <article style={ENTRY}>
                      <h3 style={ENTRY_TITLE}>
                        Round {note.round}, {note.by}
                      </h3>
                      <p style="margin: 4px 0 0">{note.text}</p>
                      {seated && (
                        <button
                          type="button"
                          style={QUIET_BUTTON}
                          onClick={() => forget({ note })}
                        >
                          Remove
                        </button>
                      )}
                    </article>
                  ))}
                </section>

                <div style="flex: 1 1 250px; min-width: 0">
                  <Sweaters
                    wearer={s.wearer}
                    sweaters={sweaters}
                    seated={seated}
                    side={side}
                    leave={standUp}
                  />
                </div>
              </div>
            </div>
          </div>
        </div>
      </div>
    ),
  };
});
