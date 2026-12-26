/** @jsxImportSource @commonfabric/pattern-language */

/**
 * The score of a choir. Singers mark the bars that they cannot sing yet, and
 * only the conductor reads the marks. The conductor sees where the choir has
 * trouble, plans the next rehearsal from that, and shows a bar on every open
 * page with one press. The owner of the space conducts.
 */

import {
  guest,
  isUnavailable,
  myRole,
  pattern,
  type PatternState,
  type Principal,
  principalOf,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

import {
  choose,
  conduct,
  dismiss,
  go,
  learned,
  lineOf,
  mark,
  meet,
  plan,
  prepare,
  reply,
  rest,
  sign,
  sing,
  tap,
  turn,
  unplan,
  writeAnswer,
  writeWords,
} from "./handlers.ts";
import {
  CARD,
  H1,
  H2,
  H3,
  LEAD,
  NOTE,
  OPEN_BAR,
  PAGE,
  PRESS,
  QUIET,
  ROW,
  voiceName,
  WIDE,
} from "./look.ts";
import { NOTES } from "./notes.ts";
import {
  MyBar,
  MyMarks,
  Rehearsal,
  Tools,
  Trouble,
  Voices,
  VoicesBelow,
} from "./people.tsx";
import { Lens, Pages } from "./pages.tsx";
import { heatOf, planned, plannedBars } from "./plan.ts";
import type { Choir } from "./schemas.ts";
import type { Contract } from "./iframe-sound/contract.ts";
import { digit, Strip, StripBelow } from "./strip.tsx";

const Player = guest<Contract>({
  document: "./iframe-sound/index.html",
  script: "./iframe-sound/guest.js",
  grants: ["autoplay"],
});

/** Resolves the verified display name from the bound Profile space. */
function profileName(profile: Choir["profile"], principal: Principal): string {
  if (profile === undefined || isUnavailable(profile.profile)) return "";
  const known = profile.profile;
  return known !== undefined &&
      principalOf(known.principal, "represents-principal") === principal
    ? known.displayName
    : "";
}

export default pattern((s: PatternState<Choir>, { viewer, utcDay }) => {
  const owns = myRole() === "owner";
  const mine = s.marks.filter((m) =>
    owns || (m.singer === viewer && !m.sample)
  );
  const readable = mine.length;
  const heat = heatOf(mine);
  const inPlan = plannedBars(s.plan);
  const person = profileName(s.profile, viewer);
  const ready = s.conductor !== "";
  const conductor = ready ? s.conductor : "The conductor";
  // A tap of the conductor turns every page. Afterwards everybody may leaf.
  const follows = s.now !== 0 && s.turnedAt !== s.taps;
  const from = follows ? lineOf(s.now) : s.turned === 0 ? 1 : s.turned;
  const { voice, now, chosen, mode, start } = s;

  const pick = choose(s);
  const show = tap(s);
  const add = plan(s);
  const open = go(s);
  const leaf = turn(s);
  const setMode = conduct(s);
  const day = meet(s);
  const voiceTo = sing(s);
  const write = mark(s);
  const done = learned(s);
  const answerTo = reply(s);
  const drop = unplan(s);
  const farewell = dismiss(s);
  return {
    now: s.now,
    plan: planned(s.plan, s.day, utcDay),
    conductor: s.conductor,
    voice,
    from,

    /** How many marks this person may read. */
    readable,
    sing: voiceTo,
    sign: sign(s),
    turn: leaf,
    choose: pick,
    go: open,
    mark: write,
    writeWords: writeWords(s),
    learned: done,
    writeAnswer: writeAnswer(s),
    reply: answerTo,
    tap: show,
    rest: rest(s),
    conduct: setMode,
    pick: add,
    unplan: drop,
    meet: day,
    prepare: prepare(s),
    dismiss: farewell,
    [TITLE]: "Last Tram",
    [UI]: (
      <cf-screen>
        <main style={PAGE}>
          <div>
            <div
              style={`${WIDE};padding-top:20px;padding-bottom:12px`}
            >
              <h1 style={H1}>Last Tram</h1>
              <p style={`${LEAD};margin-top:6px`}>
                {planned(s.plan, s.day, utcDay)}
              </p>
            </div>

            {now !== 0 && (
              <div style="position:sticky;top:0;z-index:3;background:#b3261e;color:#ffffff">
                <p
                  role="status"
                  style={`${WIDE};${ROW};margin:0 auto;padding-top:8px;padding-bottom:8px;font-size:20px;font-weight:600`}
                >
                  {owns ? "Everybody sees bar" : `${conductor} is at bar`} {now}
                  {owns && (
                    <button
                      type="button"
                      onClick={() => rest(s)({ over: true })}
                      style={QUIET}
                    >
                      Stop showing
                    </button>
                  )}
                </p>
                {!owns && voice !== 0 && (
                  <Lens
                    from={lineOf(now)}
                    place={now - lineOf(now)}
                    voice={voice}
                  />
                )}
              </div>
            )}

            {!ready && owns && (
              <div style={`${WIDE};padding-bottom:16px`}>
                <section style={CARD}>
                  <h2 style={H2}>You conduct</h2>
                  <p style="margin:8px 0 14px">
                    Singers mark the bars they cannot sing yet, and only you
                    read the marks. To show you how that looks, twelve invented
                    singers come with the score. You can send them away at any
                    time.
                  </p>
                  <button
                    type="button"
                    onClick={() => prepare(s)({ conductor: person })}
                    style={PRESS}
                  >
                    Open the score
                  </button>
                </section>
              </div>
            )}

            {voice === 0 && (
              <div style={`${WIDE};padding-bottom:14px`}>
                <h2 style={H3}>What do you sing?</h2>
                <Voices voice={voice} name={person} sing={voiceTo} />
              </div>
            )}

            {owns && (
              <div style={`${WIDE};padding-bottom:14px`}>
                <Tools mode={mode} start={start} conduct={setMode} />
                <Strip
                  bars={s.bars}
                  heat={heat}
                  planned={inPlan}
                  owns={owns}
                  mode={mode}
                  now={now}
                  chosen={chosen}
                  start={start}
                  go={open}
                  pick={add}
                  tap={show}
                />
                <p style={`${NOTE};margin-top:6px`}>
                  One box for each bar, darker where more singers have trouble.
                  A red edge means that the bar is in the plan.
                </p>
              </div>
            )}

            <Pages
              from={from}
              voice={voice}
              now={now}
              chosen={chosen}
              mode={mode}
              start={start}
              owns={owns}
              marks={s.marks}
              viewer={viewer}
              choose={pick}
              tap={show}
              plan={add}
              leaf={leaf}
            />
            {chosen !== 0 && (
              <section aria-label={`Bar ${chosen}`} style={OPEN_BAR}>
                <div style={`${ROW};justify-content:space-between`}>
                  <h2 style={H2}>Bar {chosen}</h2>
                  <button
                    type="button"
                    onClick={() =>
                      pick({ bar: chosen })}
                    style={QUIET}
                  >
                    Close
                  </button>
                </div>
                {!owns && voice !== 0 && (
                  <div>
                    <MyBar
                      bar={chosen}
                      marks={s.marks}
                      viewer={viewer}
                      conductor={conductor}
                      write={write}
                      learned={done}
                    />
                    <label style="display:block;margin-top:12px">
                      <span>Or in your own words</span>
                      <cf-input value={s.words} oncf-change={writeWords(s)} />
                    </label>
                    {person === "" && (
                      <label style="display:block;margin-top:12px">
                        <span>You have no profile. Sign your marks as</span>
                        <cf-input
                          value={s.signature}
                          oncf-change={sign(s)}
                        />
                      </label>
                    )}
                    <p style={`${ROW};margin-top:10px`}>
                      <button
                        type="button"
                        onClick={() => write({ at: chosen, words: s.words })}
                        style={QUIET}
                      >
                        Write it down
                      </button>
                      <span style={NOTE}>
                        Only you and {conductor} can read this.
                      </span>
                    </p>
                  </div>
                )}
                {!owns && voice === 0 && (
                  <p style="margin:8px 0 0">
                    Choose your voice above, and then mark what is difficult
                    here.
                  </p>
                )}
                {owns && (
                  <div>
                    <label style="display:block;margin:10px 0">
                      <span>An answer for one singer or for several</span>
                      <cf-input value={s.answer} oncf-change={writeAnswer(s)} />
                    </label>
                    <Trouble
                      bar={chosen}
                      marks={s.marks}
                      answer={s.answer}
                      reply={answerTo}
                    />
                    {digit(heat, chosen) === 0 && (
                      <p style={NOTE}>Nobody has trouble here.</p>
                    )}
                  </div>
                )}
              </section>
            )}

            {!owns && (
              <div style={`${WIDE};padding-top:14px`}>
                <StripBelow
                  bars={s.bars}
                  heat={heat}
                  planned={inPlan}
                  owns={owns}
                  mode={mode}
                  now={now}
                  chosen={chosen}
                  start={start}
                  go={open}
                  pick={add}
                  tap={show}
                />
                <p style={`${NOTE};margin-top:6px`}>
                  One box for each bar. The blue ones are your marks. A red edge
                  means that the bar is in the plan.
                </p>
              </div>
            )}

            {voice !== 0 && (
              <div style={`${WIDE};padding-top:14px`}>
                <h2 style={H3}>Your voice</h2>
                <VoicesBelow voice={voice} name={person} sing={voiceTo} />
              </div>
            )}

            <div
              style={`${WIDE};display:grid;grid-template-columns:repeat(auto-fit, minmax(300px, 1fr));gap:18px;align-items:start;padding-top:18px;padding-bottom:60px`}
            >
              <section style={CARD}>
                <h2 style={H2}>Listen</h2>
                <p style="margin:6px 0 10px">
                  {voice === 0
                    ? "All voices together."
                    : `The ${voiceName(voice)} are louder than the others.`}
                </p>
                <div style="height:156px;display:grid">
                  <Player
                    from={chosen === 0 ? from : chosen}
                    to={chosen === 0
                      ? from + 7 > 56 ? 56 : from + 7
                      : chosen + 1 > 56
                      ? 56
                      : chosen + 1}
                    voice={voice}
                    notes={NOTES}
                  />
                </div>
              </section>
              {!owns && readable > 0 && (
                <section style={CARD}>
                  <h2 style={H2}>Your marks</h2>
                  <p style={`${NOTE};margin:4px 0 10px`}>
                    They stay until you have learned the bar. Only you and{" "}
                    {conductor} can read them.
                  </p>
                  <MyMarks
                    marks={s.marks}
                    viewer={viewer}
                    conductor={conductor}
                    go={open}
                  />
                </section>
              )}
              {owns && ready && (
                <Rehearsal
                  words={planned(s.plan, s.day, utcDay)}
                  plan={s.plan}
                  samples={s.marks.some((m) => m.sample)}
                  unplan={drop}
                  meet={day}
                  dismiss={farewell}
                />
              )}
            </div>
          </div>
        </main>
      </cf-screen>
    ),
  };
});
