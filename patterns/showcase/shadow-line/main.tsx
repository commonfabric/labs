/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * People along the path of the eclipse of 2 August 2027 press when the shadow
 * reaches them, and a strip turns dark from west to east. Before that day it
 * rehearses: a simulated passage with thirty invented watchers, at the real
 * times of the real towns.
 */

import {
  isUnavailable,
  pattern,
  type PatternState,
  principalOf,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

import {
  clockWords,
  ECLIPSE_DAY,
  exactWords,
  FIRST,
  LAST,
  spanWords,
} from "./path.ts";
import { fade, moonAt, speed, thousands, wait } from "./shadow.ts";
import { Sky } from "./sky.tsx";
import {
  BIG_DARK,
  BIG_LIGHT,
  BUTTON,
  FIELD,
  HEADING,
  LINES,
  LINK_BUTTON,
  PAGE,
  QUIET,
  ROW,
} from "./styles.ts";
import {
  again,
  clouds,
  correct,
  crowd,
  dark,
  halt,
  light,
  move,
  open,
  pick,
  say,
  setLine,
  setTown,
  stand,
  type State,
  within,
} from "./watch.ts";

export default pattern((s: PatternState<State>, { viewer, utcDay }) => {
  const live = utcDay === ECLIPSE_DAY;
  const card = s.profile === undefined || isUnavailable(s.profile.profile)
    ? undefined
    : s.profile.profile;
  const known = card !== undefined &&
    principalOf(card.principal, "represents-principal") === viewer;
  const strip = s.watchers.filter((w) => !live || w.by !== undefined)
    .toSorted((a, b) => a.km - b.km);
  const mine = s.watchers.find((w) => w.by === viewer);
  const now = s.clock;
  const seen = strip.filter((w) => w.dark > 0 && (live || w.dark <= now));
  const eye = s.picked ?? mine ??
    strip.findLast((w) => w.dark > 0 && w.dark <= now && w.words !== "") ??
    strip.at(0);
  /** Whether the sky already shows what this watcher has pressed. */
  const shown = eye !== undefined &&
    (live || s.over === 0 || eye.pressed >= s.began);
  const inDark = seen.filter((w) =>
    w.light === 0 || (!live && w.light > now)
  ).length;
  const west = speed(seen, 0, 1600);
  const middle = speed(seen, 1500, 3950);
  const east = speed(seen, 3800, 6300);
  return {
    [TITLE]: "Shadow Line",
    open: open(s),
    crowd: crowd(s),
    stand: stand(s),
    dark: dark(s),
    light: light(s),
    correct: correct(s),
    say: say(s),
    move: move(s),
    halt: halt(s),
    watchers: s.watchers,
    clock: s.clock,
    inDark,
    /** The strip in plain text, for a program that reads. */
    record: strip.map((w) =>
      `${w.name}, ${w.town}: ${w.dark === 0 ? "-" : exactWords(w.dark)} ${
        w.light === 0 ? "-" : exactWords(w.light)
      }`
    ).join("\n"),
    [UI]: (
      <main style={PAGE}>
        <div style="max-width:1280px;margin:0 auto;padding:22px 24px 60px">
          <header style="display:flex;flex-wrap:wrap;gap:4px 28px;align-items:baseline;justify-content:space-between">
            <h1 style="margin:0;font-size:22px;line-height:30px;font-weight:700">
              The shadow of 2 August 2027
            </h1>
            <p style="margin:0">
              {live
                ? "Today. Every bar is a person who presses."
                : "Rehearsal. The passage is simulated and thirty of the watchers are invented. The towns and their times are real."}
            </p>
          </header>

          {eye !== undefined && (
            <Sky
              left={moonAt(now, eye.due, eye.back)}
              over={s.over}
              night={fade(
                live ? eye.dark > 0 : eye.due <= now,
                wait(eye.due, s.from, now, s.over),
                s.over,
              )}
              day={fade(
                live ? eye.light === 0 : eye.back > now,
                wait(eye.back, s.from, now, s.over),
                s.over,
              )}
              cloud={eye.cloud}
              who={`${eye === mine ? "You" : eye.name}, ${eye.town}`}
              when={!(eye.dark > 0 && (live || eye.dark <= now)) || !shown
                ? `The shadow should come at ${
                  exactWords(eye.due + eye.ahead * 3600)
                }.`
                : eye.light > 0 && (live || eye.light <= now)
                ? `Dark from ${exactWords(eye.dark + eye.ahead * 3600)} for ${
                  spanWords(eye.light - eye.dark)
                }.`
                : `Dark since ${exactWords(eye.dark + eye.ahead * 3600)}.`}
              words={live || (s.over === 0 && eye.light <= now)
                ? eye.words
                : ""}
            />
          )}

          <div style="overflow-x:auto;overflow-y:hidden">
            <div style={`min-width:${strip.length * 2}px`}>
              <div
                role="group"
                aria-label="The watchers, from west to east"
                style={`display:flex;height:210px;gap:${
                  strip.length > 100 ? "0" : "2px"
                }`}
              >
                {strip.map((w) => {
                  const isDark = w.dark > 0 && (live || w.dark <= now);
                  const isLight = w.light > 0 && (live || w.light <= now);
                  const first = w.pressed >= s.began
                    ? 0
                    : wait(w.dark, s.from, now, s.over);
                  const second = w.pressed >= s.began
                    ? 0
                    : wait(w.light, s.from, now, s.over);
                  return (
                    <button
                      type="button"
                      aria-label={`${w.name}, ${w.town}: ${
                        !isDark
                          ? "not dark yet"
                          : isLight
                          ? "light again"
                          : "dark"
                      }${w.cloud ? ", under cloud" : ""}`}
                      aria-pressed={w === s.picked}
                      onClick={() => pick(s)({ watcher: w })}
                      style={`position:relative;flex:1 1 0;min-width:0;height:210px;box-sizing:border-box;padding:0;cursor:pointer;border-radius:0;border:${
                        w.by === viewer
                          ? "3px solid #d2341f"
                          : "0 solid #d2341f"
                      };background-color:${w.cloud ? "#c9ced4" : "#ffffff"}`}
                    >
                      <span
                        style={`position:absolute;left:0;right:0;top:0;bottom:0;background-color:${
                          w.cloud ? "#4c5162" : "#10163a"
                        };${fade(isDark, first, s.over)}`}
                      />
                      <span
                        style={`position:absolute;left:0;right:0;top:0;bottom:0;background-color:${
                          w.cloud ? "#a9adb3" : "#ffc83d"
                        };${fade(isLight, second, s.over)}`}
                      />
                    </button>
                  );
                })}
              </div>
              <div style="position:relative;height:26px;margin:6px 0 0;font-weight:600">
                <span style="position:absolute;top:0;left:0">Cádiz</span>
                <span
                  style={`position:absolute;top:0;left:${
                    (100 * strip.filter((w) => w.km < 1542).length) /
                    Math.max(1, strip.length)
                  }%`}
                >
                  Sfax
                </span>
                <span
                  style={`position:absolute;top:0;left:${
                    (100 * strip.filter((w) => w.km < 3869).length) /
                    Math.max(1, strip.length)
                  }%`}
                >
                  Luxor
                </span>
              </div>
            </div>
          </div>
          <p style={QUIET}>
            Each bar is one person, from Cádiz in the west to Bosaso in the
            east. White: the shadow is still to come. Dark: in the shadow.
            Yellow: light again. Gray: under a cloud. Press a bar to see that
            sky.
          </p>

          <div style="display:flex;flex-wrap:wrap;gap:34px 56px;margin:30px 0 0">
            <section
              aria-label="Your place on the path"
              style="flex:1 1 440px;min-width:0"
            >
              {mine === undefined
                ? (
                  <div>
                    <h2 style={HEADING}>Where will you stand?</h2>
                    <div style={ROW}>
                      <select
                        aria-label="Your town on the path"
                        value={s.town}
                        onChange={setTown(s)}
                        style={FIELD}
                      >
                        <option value="Cádiz">Cádiz</option>
                        <option value="Tangier">Tangier</option>
                        <option value="Gibraltar">Gibraltar</option>
                        <option value="Ceuta">Ceuta</option>
                        <option value="Marbella">Marbella</option>
                        <option value="Málaga">Málaga</option>
                        <option value="Melilla">Melilla</option>
                        <option value="Oran">Oran</option>
                        <option value="M’Sila">M’Sila</option>
                        <option value="Kasserine">Kasserine</option>
                        <option value="Gafsa">Gafsa</option>
                        <option value="Gabès">Gabès</option>
                        <option value="Sfax">Sfax</option>
                        <option value="Houmt Souk">Houmt Souk</option>
                        <option value="Benghazi">Benghazi</option>
                        <option value="Siwa">Siwa</option>
                        <option value="Minya">Minya</option>
                        <option value="Asyut">Asyut</option>
                        <option value="Sohag">Sohag</option>
                        <option value="Qena">Qena</option>
                        <option value="Luxor">Luxor</option>
                        <option value="Edfu">Edfu</option>
                        <option value="Jeddah">Jeddah</option>
                        <option value="Mecca">Mecca</option>
                        <option value="Khamis Mushait">Khamis Mushait</option>
                        <option value="Sanaa">Sanaa</option>
                        <option value="Bosaso">Bosaso</option>
                      </select>
                      <button
                        type="button"
                        data-pending-group="stand"
                        data-pending-text="Drawing your bar …"
                        onClick={() => stand(s)({ town: s.town })}
                        style={BUTTON}
                      >
                        Stand here
                      </button>
                    </div>
                    <p style={QUIET}>
                      You get a bar in the strip, outlined in red. {known
                        ? ""
                        : "Without a profile the others see you as Somebody."}
                    </p>
                    <p role="status" style="min-height:26px;margin:0">
                      <span data-pending-output="stand" />
                    </p>
                  </div>
                )
                : (
                  <div>
                    <h2 style={HEADING}>
                      {mine.dark === 0
                        ? `In ${mine.town} the shadow should come at ${
                          exactWords(mine.due + mine.ahead * 3600)
                        }.`
                        : mine.light === 0
                        ? `You saw it get dark at ${
                          exactWords(mine.dark + mine.ahead * 3600)
                        }.`
                        : `You saw it dark from ${
                          exactWords(mine.dark + mine.ahead * 3600)
                        } to ${exactWords(mine.light + mine.ahead * 3600)}.`}
                    </h2>
                    <div style={ROW}>
                      <button
                        type="button"
                        disabled={mine.dark !== 0}
                        data-pending-group="press"
                        data-pending-text="Noting the second …"
                        onClick={dark(s)}
                        style={`${BIG_DARK};opacity:${
                          mine.dark === 0 ? "1" : "0.35"
                        }`}
                      >
                        It is dark
                      </button>
                      <button
                        type="button"
                        disabled={mine.dark === 0 || mine.light !== 0}
                        data-pending-group="press"
                        data-pending-text="Noting the second …"
                        onClick={light(s)}
                        style={`${BIG_LIGHT};opacity:${
                          mine.dark !== 0 && mine.light === 0 ? "1" : "0.35"
                        }`}
                      >
                        It is light again
                      </button>
                    </div>
                    <p role="status" style="min-height:26px;margin:4px 0 0">
                      <span data-pending-output="press" />
                    </p>
                    {mine.dark !== 0 && (
                      <div style={ROW}>
                        <span>Pressed late?</span>
                        <button
                          type="button"
                          onClick={() => correct(s)({ seconds: -10 })}
                          style={BUTTON}
                        >
                          10 seconds earlier
                        </button>
                        <button
                          type="button"
                          onClick={() => correct(s)({ seconds: -1 })}
                          style={BUTTON}
                        >
                          1 second earlier
                        </button>
                        <button
                          type="button"
                          onClick={() => correct(s)({ seconds: 1 })}
                          style={BUTTON}
                        >
                          1 second later
                        </button>
                        <button
                          type="button"
                          onClick={again(s)}
                          style={LINK_BUTTON}
                        >
                          Press again
                        </button>
                      </div>
                    )}
                    <div style={ROW}>
                      <button
                        type="button"
                        aria-pressed={mine.cloud}
                        onClick={clouds(s)}
                        style={BUTTON}
                      >
                        {mine.cloud
                          ? "The cloud is gone"
                          : "There is a cloud over me"}
                      </button>
                    </div>
                    <label style="display:block;margin:16px 0 0;font-weight:600">
                      One line about what you saw
                      <input
                        aria-label="One line about what you saw"
                        value={s.line}
                        onChange={setLine(s)}
                        style={`${FIELD};display:block;width:100%`}
                      />
                    </label>
                    <div style={ROW}>
                      <button
                        type="button"
                        data-pending-group="say"
                        data-pending-text="Adding your line …"
                        onClick={() => say(s)({ words: s.line })}
                        style={BUTTON}
                      >
                        Add my line
                      </button>
                      <span role="status">
                        <span data-pending-output="say" />
                      </span>
                    </div>
                  </div>
                )}
            </section>

            <section
              aria-label="The passage"
              style="flex:1 1 440px;min-width:0"
            >
              <h2 style={HEADING}>
                {live
                  ? `${inDark} people are in the dark.`
                  : s.over === 0
                  ? `${
                    clockWords(now)
                  } UTC. ${inDark} of ${strip.length} are in the dark.`
                  : `The passage runs from ${clockWords(s.from)} to ${
                    clockWords(now)
                  } UTC, in ${spanWords(s.over)}.`}
              </h2>
              {!live && (
                <div>
                  <div style={ROW}>
                    <button
                      type="button"
                      data-pending-group="passage"
                      data-pending-text={`Target ${
                        clockWords(within(LAST))
                      } UTC`}
                      onClick={() => move(s)({ to: LAST, over: 90 })}
                      style={BUTTON}
                    >
                      Play to the end in 90 seconds
                    </button>
                    <button
                      type="button"
                      data-pending-group="passage"
                      data-pending-text={`Target ${
                        clockWords(within(now + 240))
                      } UTC`}
                      onClick={() => move(s)({ to: now + 240, over: 240 })}
                      style={BUTTON}
                    >
                      Play four minutes at real speed
                    </button>
                    {s.over !== 0 && (
                      <button type="button" onClick={halt(s)} style={BUTTON}>
                        Stop here
                      </button>
                    )}
                  </div>
                  <div style={ROW}>
                    <button
                      type="button"
                      data-pending-group="passage"
                      data-pending-text={`Target ${
                        clockWords(within(FIRST))
                      } UTC`}
                      onClick={() => move(s)({ to: FIRST, over: 0 })}
                      style={BUTTON}
                    >
                      Back to the start
                    </button>
                    {mine !== undefined && (
                      <button
                        type="button"
                        data-pending-group="passage"
                        data-pending-text={`Target ${
                          clockWords(within(mine.due - 30))
                        } UTC`}
                        onClick={() => move(s)({ to: mine.due - 30, over: 0 })}
                        style={BUTTON}
                      >
                        Go to 30 seconds before my shadow
                      </button>
                    )}
                    <button
                      type="button"
                      data-pending-group="passage"
                      data-pending-text={`Target ${
                        clockWords(within(now - 300))
                      } UTC`}
                      onClick={() => move(s)({ to: now - 300, over: 0 })}
                      style={LINK_BUTTON}
                    >
                      5 minutes back
                    </button>
                    <button
                      type="button"
                      data-pending-group="passage"
                      data-pending-text={`Target ${
                        clockWords(within(now + 300))
                      } UTC`}
                      onClick={() => move(s)({ to: now + 300, over: 2 })}
                      style={LINK_BUTTON}
                    >
                      5 minutes on
                    </button>
                  </div>
                  <p style={QUIET}>
                    The passage moves for everybody.{" "}
                    <span data-pending-output="passage" />
                  </p>
                </div>
              )}
              {west > 0 && (
                <p style="margin:18px 0 0">
                  The presses give the speed of the shadow:{" "}
                  <strong>{thousands(west)} km/h</strong> from Cádiz to Tunisia
                  {middle > 0 && (
                    <span>
                      , <strong>{thousands(middle)} km/h</strong> on to Luxor
                    </span>
                  )}
                  {east > 0 && (
                    <span>
                      , <strong>{thousands(east)} km/h</strong> from there to
                      {" "}
                      Somalia
                    </span>
                  )}.
                </p>
              )}
            </section>
          </div>

          <h2 style={`${HEADING};margin:44px 0 10px`}>What they saw</h2>
          <ul style={LINES}>
            {strip.filter((w) =>
              w.words !== "" && (live || (w.light > 0 && w.light <= now))
            ).map((w) => (
              <li style="display:block;flex:1 1 270px">
                <p style="margin:0;font-size:19px;line-height:27px">
                  “{w.words}”
                </p>
                <p style={QUIET}>
                  {w.name}, {w.town}, {clockWords(w.light + w.ahead * 3600)}
                </p>
              </li>
            ))}
          </ul>
        </div>
      </main>
    ),
  };
});
