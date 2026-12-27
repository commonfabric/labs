/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * The weather station of a small harbor town, and what people in its pub
 * remember of the weather. A person sees what the station measured only for the
 * weeks that they wrote a memory of. The town, its people and its measurements
 * are invented.
 */

import {
  myRole,
  pattern,
  type PatternState,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

import { Axes } from "./axes.tsx";
import {
  CHRISTMAS,
  FIRST,
  isoDay,
  place,
  weekName,
  weekYear,
} from "./calendar.ts";
import {
  BAR_NAME,
  barStyle,
  CHART_SPACE,
  dotStyle,
  festiveStyle,
  figure,
  figuresUpTo,
  frameStyle,
  hitRowStyle,
  numberStyle,
  openStyle,
  paint,
  rowStyle,
  sheetStyle,
  strikeStyle,
  upTo,
  windowStyle,
  WINTER_NAME,
} from "./chart.ts";
import {
  ask,
  chooseDay,
  choosePerson,
  doubt,
  hold,
  invited,
  look,
  openBook,
  pickGuess,
  pickSnow,
  pickWarmth,
  record,
  remember,
  sign,
  step,
  tell,
  visit,
  zoom,
} from "./handlers.ts";
import { agrees, answers, sees, seesWeek } from "./judge.ts";
import { Header } from "./header.tsx";
import { Legend } from "./legend.tsx";
import { Doubters, Memories, Note } from "./notes.tsx";
import { Reading } from "./reading.tsx";
import { levelNameStyle, levelStyle, Scene } from "./scene.tsx";
import type { State } from "./state.ts";
import { COPIED, pasteWords, READY, winterAt } from "./station.ts";
import {
  AVATAR,
  chip,
  choice,
  HEADING,
  LINK,
  mainButton,
  MUTED,
  note,
  PAGE,
  PANEL,
  PENDING,
  QUIET,
  SELECT,
  shown,
  SMALL_HEADING,
  tab,
  TABS,
  verdict,
} from "./styles.ts";
import {
  age,
  capital,
  christmasWords,
  NO_NAME,
  placeWords,
  questionWords,
  readingWords,
  snowDepth,
  snowRange,
  snowWords,
  warmthRange,
  warmthWords,
  warning,
  winterWords,
} from "./words.ts";

/** Shows for a moment after a press that brings another part of the book. */
const TURNING = "Turning the pages…";

/** Shows for a moment after a press on an answer. */
const CHOOSING = "Choosing this answer…";

/** Memories on the board, so that a long list still fits the limit of a view. */
const NEWEST = 40;

/** The pub's memories and the station's book, seen by one person. */
export default pattern((s: PatternState<State>, { viewer }) => {
  const mine = s.memories.filter((memory) => memory.by === viewer);
  const revealed = mine.filter((memory) => memory.opened);
  const confirmed = revealed.filter((memory) => {
    const book = s.book.at(memory.start - FIRST);
    const sums = s.totals.find((one) => one.christmases > 0);
    return memory.kind === "week"
      ? book !== undefined &&
        agrees(
          memory,
          book.temps.at(memory.week) ?? 0,
          book.snows.at(memory.week) ?? 0,
        )
      : sums !== undefined &&
        memory.guess ===
          (memory.kind === "christmas" ? sums.often : sums.colder);
  }).length;

  const keeper = myRole() === "owner";
  const known = s.shelves.reduce((sum: number, shelf) => sum + shelf.weeks, 0);
  const asking = s.asking ?? "week";
  const weekly = asking === "week";
  const guess = s.guess ?? -1;
  const here = place(s.start, s.week);
  const days = weekName(s.start, s.week);

  // What this person may see is decided here. Below, each value from the book
  // depends on `open`, on `seen`, on a further call of `sees` or on
  // `revealed`, the viewer's memories after the second step.
  const open = seesWeek(s.opened, s.christmases, s.winters, s.start, s.week);
  const seen = weekly
    ? open
    : sees(s.opened, s.christmases, s.winters, asking, s.start, s.week);

  const page = open ? s.book.at(s.start - FIRST) : undefined;
  const temperature = page === undefined ? 0 : page.temps.at(s.week) ?? 0;
  const depth = page === undefined ? 0 : page.snows.at(s.week) ?? 0;
  const struck = open &&
    s.strikes.some((one) => one.start === s.start && one.week === s.week);
  const remark = open
    ? s.remarks.findLast((one) => one.start === s.start && one.week === s.week)
      ?.text ?? ""
    : "";
  const totals = seen ? s.totals.find((one) => one.christmases > 0) : undefined;
  const fitting = totals === undefined
    ? -1
    : asking === "christmas"
    ? totals.often
    : totals.colder;
  const answer = open && weekly
    ? readingWords(temperature, depth)
    : totals === undefined || weekly
    ? ""
    : asking === "christmas"
    ? totals.white
    : totals.warming;
  const detail = totals !== undefined && asking === "winters"
    ? totals.averages
    : "";

  // The viewer's memory that answers this question or opens this week. While
  // its author has not opened the book, a button for that replaces the form.
  const own = mine.find((memory) => answers(memory, asking, s.start, s.week));
  const warmth = own === undefined ? s.warmth ?? -1 : own.warmth;
  const snow = own === undefined ? s.snow ?? -1 : own.snow;
  const written = !seen && own !== undefined;
  const doubters = s.doubts.filter((one) =>
    open && one.start === s.start && one.week === s.week
  );

  const checked = pasteWords(s.paste, known);

  const goTo = look(s);
  const move = step(s);
  const askFor = ask(s);
  const write = remember(s);
  const enter = sign(s);
  const reveal = openBook(s);
  const show = visit(s);
  const chooseWarmth = pickWarmth(s);
  const chooseSnow = pickSnow(s);
  const chooseGuess = pickGuess(s);
  const disagree = doubt(s);
  const copy = record(s);
  const type = hold(s);
  const changeView = zoom(s);
  const only = choosePerson(s);

  return {
    sign: enter,
    remember: write,
    tell: tell(s),
    open: reveal,
    doubt: disagree,
    record: copy,
    look: goTo,
    ask: askFor,
    invited: invited(s),
    regulars: s.regulars,
    memories: s.memories,
    shelves: s.shelves,
    /** What the station says about the view, or nothing while it is hidden. */
    reading: answer,
    struck,
    total: mine.length,
    confirmed,
    [TITLE]: "It always snowed at Christmas",
    [UI]: (
      <div style={PAGE}>
        <Header
          name={s.name}
          memories={mine.length}
          confirmed={confirmed}
        />

        <div style="display:flex;flex-wrap:wrap;gap:24px 32px;align-items:flex-start">
          <section aria-label="The chart" style="flex:0 1 auto;max-width:100%">
            <div style={CHART_SPACE}>
              <div style="position:relative;display:inline-block;vertical-align:top">
                <div style={windowStyle(s.closer)}>
                  <div style={sheetStyle(s.closer, s.start, s.week)}>
                    <div
                      role="img"
                      aria-label={`${known} weeks from July 1961, one row for each winter. White cells are hidden until you write a memory.`}
                    >
                      {s.shelves.map((shelf) => {
                        const book = s.book.at(shelf.start - FIRST);
                        const first = place(shelf.start, 0);
                        const festive = first + CHRISTMAS <
                          Math.max(s.christmases, s.winters);
                        const cold = festive && book !== undefined
                          ? book.temps.at(CHRISTMAS) ?? 0
                          : 0;
                        const deep = festive && book !== undefined
                          ? book.snows.at(CHRISTMAS) ?? 0
                          : 0;
                        return (
                          <div style={rowStyle(s.closer)}>
                            <div
                              style={paint(
                                shelf.start,
                                book === undefined ? shelf.cover : upTo(
                                  shelf.cover,
                                  book.colors,
                                  first,
                                  shelf.weeks,
                                  s.winters,
                                ),
                                s.closer,
                                !weekly && !s.closer,
                              )}
                            />
                            <div
                              style={festiveStyle(
                                shelf.start,
                                cold,
                                festive,
                                s.closer,
                              )}
                            >
                              {s.closer && festive && s.winters <= first
                                ? figure(cold)
                                : ""}
                            </div>
                            <div style={numberStyle(true)}>
                              {s.closer && book !== undefined
                                ? figuresUpTo(book.darks, first, s.winters)
                                : ""}
                            </div>
                            <div style={numberStyle(false)}>
                              {s.closer && book !== undefined
                                ? figuresUpTo(book.lights, first, s.winters)
                                : ""}
                            </div>
                            {!s.closer && shelf.start % 10 === 0 && (
                              <span style={WINTER_NAME}>{shelf.start}</span>
                            )}
                            {!s.closer && (
                              <div style={barStyle(shelf.start, deep)}>
                                {deep > 0 && (
                                  <span style={BAR_NAME}>{deep}</span>
                                )}
                              </div>
                            )}
                          </div>
                        );
                      })}
                      {revealed.filter((memory) => memory.kind === "week").map(
                        (memory) => {
                          const book = s.book.at(memory.start - FIRST);
                          const cold = book === undefined
                            ? 0
                            : book.temps.at(memory.week) ?? 0;
                          return (
                            <div
                              style={openStyle(
                                memory.start,
                                memory.week,
                                cold,
                                s.closer,
                              )}
                            >
                              {s.closer ? figure(cold) : ""}
                            </div>
                          );
                        },
                      )}
                      {s.strikes.filter((one) =>
                        seesWeek(
                          s.opened,
                          s.christmases,
                          s.winters,
                          one.start,
                          one.week,
                        )
                      ).map((one) => (
                        <div
                          style={strikeStyle(one.start, one.week, s.closer)}
                        />
                      ))}
                      {s.shelves.map((shelf) => (
                        <div style={hitRowStyle(s.closer, shelf.start)}>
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
                            25,
                            26,
                            27,
                            28,
                            29,
                            30,
                            31,
                            32,
                            33,
                            34,
                            35,
                            36,
                            37,
                            38,
                            39,
                            40,
                            41,
                            42,
                            43,
                            44,
                            45,
                            46,
                            47,
                            48,
                            49,
                            50,
                            51,
                          ].map((week) => (
                            <span
                              style="flex:1 1 0"
                              onClick={() => goTo({ start: shelf.start, week })}
                            />
                          ))}
                        </div>
                      ))}
                      {s.memories.filter((memory) => memory.kind === "week")
                        .map((memory) => (
                          <span
                            style={dotStyle(
                              memory.start,
                              memory.week,
                              memory.warmth,
                              memory.earlier,
                              s.closer,
                            )}
                            onClick={() =>
                              goTo({ start: memory.start, week: memory.week })}
                          />
                        ))}
                    </div>
                    <button
                      type="button"
                      title="Arrow keys move through the chart"
                      aria-label={`${days}. Arrow keys move through the chart.`}
                      style={frameStyle(
                        s.closer,
                        s.start,
                        s.week,
                        temperature,
                        struck,
                        open,
                      )}
                      onClick={() => changeView()}
                    >
                      {s.closer && open ? figure(temperature) : ""}
                    </button>
                  </div>
                </div>
                <Axes
                  closer={s.closer}
                  start={s.start}
                  week={s.week}
                  last={winterAt(known - 1)}
                />
              </div>
              {/* Without allowRepeat. A key that is held down would send steps */}
              {/* faster than the server answers them. */}
              <cf-keybind
                code="ArrowLeft"
                preventDefault
                oncf-keybind={() => move({ by: -1, known })}
              />
              <cf-keybind
                code="ArrowRight"
                preventDefault
                oncf-keybind={() => move({ by: 1, known })}
              />
              <cf-keybind
                code="ArrowUp"
                preventDefault
                oncf-keybind={() => move({ by: -52, known })}
              />
              <cf-keybind
                code="ArrowDown"
                preventDefault
                oncf-keybind={() => move({ by: 52, known })}
              />
              <div style="display:flex;flex-wrap:wrap;gap:8px 18px;align-items:center;margin:12px 0 0;font-size:13px;color:#34485f">
                <Legend
                  bars={s.christmases + s.winters > 0}
                  coldest="−12°"
                  warmest="20°"
                />
                <button
                  type="button"
                  data-pending-group="chart"
                  data-pending-text="Drawing the chart…"
                  style={`${QUIET};min-width:138px`}
                  onClick={() => changeView()}
                >
                  {s.closer ? "Show all winters" : "Look closer"}
                </button>
                <span data-pending-output="chart" />
              </div>
            </div>
          </section>

          <section
            aria-label="Memories and readings"
            style="flex:1 1 360px;max-width:560px;min-width:0"
          >
            <div style={TABS}>
              <button
                type="button"
                aria-pressed={weekly}
                data-pending-group="view"
                data-pending-text={TURNING}
                style={tab(weekly)}
                onClick={() => askFor({ kind: "week" })}
              >
                One week
              </button>
              <button
                type="button"
                aria-pressed={asking === "christmas"}
                data-pending-group="view"
                data-pending-text={TURNING}
                style={tab(asking === "christmas")}
                onClick={() => askFor({ kind: "christmas" })}
              >
                Every Christmas
              </button>
              <button
                type="button"
                aria-pressed={asking === "winters"}
                data-pending-group="view"
                data-pending-text={TURNING}
                style={tab(asking === "winters")}
                onClick={() => askFor({ kind: "winters" })}
              >
                Every winter
              </button>
            </div>

            <div style={PANEL}>
              <span
                style={`${PENDING};margin:-16px 0 0`}
                data-pending-output="view"
              />
              {weekly && (
                <div>
                  <div style="display:flex;gap:6px;align-items:center;margin:0 0 12px">
                    <input
                      type="date"
                      aria-label="A day in the week"
                      style={SELECT}
                      value={isoDay(s.start, s.week)}
                      onChange={chooseDay(s)}
                    />
                    <button
                      type="button"
                      aria-label="Previous week"
                      data-pending-group="view"
                      data-pending-text={TURNING}
                      style={QUIET}
                      onClick={() => move({ by: -1, known })}
                    >
                      ←
                    </button>
                    <button
                      type="button"
                      aria-label="Next week"
                      data-pending-group="view"
                      data-pending-text={TURNING}
                      style={QUIET}
                      onClick={() => move({ by: 1, known })}
                    >
                      →
                    </button>
                  </div>
                  <div style="position:relative">
                    <Scene
                      week={s.week}
                      warmth={open ? -1 : warmth}
                      snow={open ? -1 : snow}
                      open={open}
                      temperature={temperature}
                      depth={depth}
                    />
                    {s.memories.filter((memory) =>
                      memory.kind === "week" && memory.start === s.start &&
                      memory.week === s.week && memory.snow >= 0
                    ).map((
                      memory,
                    ) => (
                      <div style={levelStyle(snowDepth(memory.snow))}>
                        <span
                          style={levelNameStyle(
                            memory.earlier,
                          )}
                        >
                          {memory.name}
                        </span>
                      </div>
                    ))}
                  </div>
                </div>
              )}

              <Reading
                title={weekly && s.week !== CHRISTMAS
                  ? days
                  : questionWords(asking, s.start)}
                dates={weekly && s.week === CHRISTMAS ? days : ""}
                answer={answer}
                measured={here < known}
                written={written}
                detail={detail}
                remark={weekly ? remark : ""}
                struck={weekly && struck}
              />
              <span style={PENDING} data-pending-output="reading" />
              {weekly && open && !struck && (
                <div style="display:flex;flex-wrap:wrap;gap:8px 12px;align-items:center;margin:10px 0 0">
                  {doubters.length > 0 && (
                    <Doubters
                      names={doubters.map((one) => one.name).join(" and ")}
                      several={doubters.length > 1}
                    />
                  )}
                  {!doubters.some((one) => one.by === viewer) && (
                    <button
                      type="button"
                      style={QUIET}
                      data-pending-group="reading"
                      data-pending-text="Writing that down…"
                      onClick={() => disagree({ start: s.start, week: s.week })}
                    >
                      The station was wrong
                    </button>
                  )}
                </div>
              )}

              {!seen && own !== undefined && (
                <button
                  type="button"
                  data-pending-group="reading"
                  data-pending-text="Opening the station's book…"
                  style={`${mainButton(true)};margin:10px 0 0`}
                  onClick={() =>
                    reveal({
                      kind: own.kind,
                      start: own.start,
                      week: own.week,
                    })}
                >
                  Open the station's book
                </button>
              )}

              <div
                style={shown(
                  !seen && !written && here < known && s.name !== "",
                )}
              >
                {weekly && (
                  <div>
                    <h3 style={SMALL_HEADING}>
                      How deep was the snow? Your age then:{" "}
                      {age(weekYear(s.start, s.week) - s.born)}
                    </h3>
                    <div style="display:flex;flex-wrap:wrap;gap:6px">
                      {[0, 1, 2, 3, 4, 5].map((level) => (
                        <button
                          type="button"
                          aria-pressed={snow === level}
                          data-pending-group="answer"
                          data-pending-text={CHOOSING}
                          style={choice(snow === level)}
                          onClick={() => chooseSnow({ step: level })}
                        >
                          {capital(snowWords(level))}{" "}
                          <span style="display:block;font-size:12px">
                            {snowRange(level)}
                          </span>
                        </button>
                      ))}
                    </div>
                    <h3 style={SMALL_HEADING}>How warm was the week?</h3>
                    <div style="display:flex;flex-wrap:wrap;gap:6px">
                      {[0, 1, 2, 3, 4, 5].map((level) => (
                        <button
                          type="button"
                          aria-pressed={warmth === level}
                          data-pending-group="answer"
                          data-pending-text={CHOOSING}
                          style={choice(warmth === level)}
                          onClick={() => chooseWarmth({ step: level })}
                        >
                          {capital(warmthWords(level))}{" "}
                          <span style="display:block;font-size:12px">
                            {warmthRange(level)}
                          </span>
                        </button>
                      ))}
                    </div>
                  </div>
                )}
                {!weekly && (
                  <div style="display:grid;gap:6px;margin:12px 0 0">
                    {[0, 1, 2, 3, 4].map((level) => (
                      <button
                        type="button"
                        aria-pressed={guess === level}
                        data-pending-group="answer"
                        data-pending-text={CHOOSING}
                        style={choice(guess === level)}
                        onClick={() => chooseGuess({ step: level })}
                      >
                        {asking === "christmas"
                          ? christmasWords(level)
                          : winterWords(level)}
                      </button>
                    ))}
                  </div>
                )}
                <span
                  style={`${PENDING};margin:0 0 -12px`}
                  data-pending-output="answer"
                />
                <h3 style={SMALL_HEADING}>What do you remember?</h3>
                <cf-message-input
                  aria-label="What do you remember?"
                  placeholder="In your own words"
                  buttonText="Write it down"
                  disabled={weekly ? snow < 0 && warmth < 0 : guess < 0}
                  oncf-send={write}
                />
                <p style={MUTED}>{warning(asking)}</p>
              </div>
              {(s.name === "" || s.name === NO_NAME) && (
                <div>
                  <h3 style={SMALL_HEADING}>
                    {s.name === ""
                      ? "Sign the guest list to write memories"
                      : "Sign again when you have a profile"}
                  </h3>
                  <cf-message-input
                    aria-label="Your year of birth"
                    placeholder="Your year of birth"
                    buttonText="Sign"
                    oncf-send={enter}
                  />
                  <p style={MUTED}>
                    Your name comes from your profile in Home. Without a profile
                    you are “A visitor”.
                  </p>
                </div>
              )}
              <Memories
                memories={s.memories}
                kind={asking}
                start={s.start}
                week={s.week}
                seen={seen}
                temperature={temperature}
                depth={depth}
                fitting={fitting}
              />
            </div>
          </section>
        </div>

        <section aria-label="The board" style="margin:36px 0 0">
          <h2 style={HEADING}>What people remember</h2>
          {s.memories.length > NEWEST && s.person === undefined && (
            <p style={MUTED}>
              {`These are the newest ${NEWEST} of ${s.memories.length} memories. Choose a person to see theirs.`}
            </p>
          )}
          <div style="display:flex;flex-wrap:wrap;gap:6px;margin:12px 0 0">
            {s.regulars.map((regular) => (
              <button
                type="button"
                aria-pressed={s.person === regular.who}
                data-pending-group="board"
                data-pending-text="Looking through the memories…"
                style={chip(s.person === regular.who)}
                onClick={() => only({ who: regular.who })}
              >
                <cf-avatar
                  name={regular.name}
                  alt=""
                  size="xs"
                  style={AVATAR}
                />{" "}
                {regular.name}{" "}
                {s.memories.filter((memory) => memory.by === regular.who)
                  .length}
              </button>
            ))}
          </div>
          <span style={PENDING} data-pending-output="board" />
          <div role="list" style="display:flex;flex-wrap:wrap;gap:12px">
            {s.memories.filter((memory) =>
              s.person === undefined || s.person === memory.by
            ).slice(-NEWEST).toReversed().map((memory) => {
              const visible = sees(
                s.opened,
                s.christmases,
                s.winters,
                memory.kind,
                memory.start,
                memory.week,
              );
              const book = visible && memory.kind === "week"
                ? s.book.at(memory.start - FIRST)
                : undefined;
              const measured = book === undefined
                ? 0
                : book.temps.at(memory.week) ?? 0;
              const lying = book === undefined
                ? 0
                : book.snows.at(memory.week) ?? 0;
              return (
                <div role="listitem" style={note(visible)}>
                  <Note
                    name={memory.name}
                    text={memory.text}
                    source={memory.source}
                    good={agrees(
                      memory,
                      measured,
                      lying,
                    )}
                    reading={book === undefined
                      ? ""
                      : readingWords(measured, lying)}
                  />
                  <button
                    type="button"
                    style={LINK}
                    onClick={() =>
                      show({
                        kind: memory.kind,
                        start: memory.start,
                        week: memory.week,
                      })}
                  >
                    {placeWords(memory.kind, memory.start, memory.week)}
                  </button>
                </div>
              );
            })}
          </div>
        </section>

        {keeper && (
          <section
            aria-label="The station's book"
            style="margin:36px 0 0;max-width:640px"
          >
            <h2 style={HEADING}>The station's book</h2>
            <p style={MUTED}>
              Only you see this part. Paste new lines from the station, such as
              “2026-11-25 1.8 0”: the first day of the week, the average
              temperature and the snow in centimeters.
            </p>
            {s.paste !== COPIED && (
              <cf-textarea
                aria-label="New measurements"
                rows={4}
                value={s.paste}
                oncf-input={type}
                style="display:block;margin:10px 0"
              />
            )}
            <div style="display:flex;flex-wrap:wrap;gap:8px 14px;align-items:center">
              {s.paste === COPIED
                ? (
                  <button
                    type="button"
                    style={QUIET}
                    onClick={() => type({ value: "" })}
                  >
                    Paste more
                  </button>
                )
                : (
                  <button
                    type="button"
                    disabled={!checked.startsWith(READY)}
                    data-pending-group="keeper"
                    data-pending-text="Copying…"
                    style={mainButton(checked.startsWith(READY))}
                    onClick={() => copy({ text: s.paste })}
                  >
                    Copy into the book
                  </button>
                )}
              <p
                role="status"
                aria-label="Lines"
                style={verdict(s.paste === COPIED || checked.startsWith(READY))}
              >
                {checked}
              </p>
            </div>
            <span style={PENDING} data-pending-output="keeper" />
            {!s.invited && (
              <div style="margin:18px 0 0">
                <p style={MUTED}>
                  Let everyone who has the link read and write memories.
                </p>
                <cf-space-act
                  act="grant"
                  subject="everyone"
                  role="writer"
                  verb="invited"
                />
              </div>
            )}
          </section>
        )}
      </div>
    ),
  };
});
