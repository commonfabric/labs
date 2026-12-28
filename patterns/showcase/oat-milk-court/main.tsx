/** @jsxImportSource @commonfabric/pattern-language */

/**
 * An office tries its small offenses. The server draws a jury, the jurors put
 * votes into sealed envelopes, and all envelopes open together. The reason of
 * a juror becomes a rule that later cases cite.
 */

import {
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
  Envelope,
  GuiltyStamp,
  Lots,
  NotGuiltyStamp,
  Waiting,
} from "./art.tsx";
import {
  BookHead,
  Facts,
  Head,
  Initial,
  NoCase,
  Secrecy,
  SideHead,
} from "./front.tsx";
import {
  askFor,
  breakSeal,
  cite,
  describe,
  explain,
  file,
  keepCourt,
  look,
  lookUp,
  openEnvelopes,
  plead,
  prepare,
  settle,
  startFiling,
  stopFiling,
  suspectNobody,
  suspectOne,
  swearIn,
  takeBack,
  vote,
  writeBecause,
  writeCharge,
  writePlea,
  writeStake,
} from "./handlers.ts";
import {
  CHOSEN,
  GREEN,
  H2,
  H3,
  NOTE,
  PAGE,
  PAPER,
  pleaText,
  plural,
  PRESS,
  progress,
  QUIET,
  RED,
  SLAB,
  SLIP,
  SMALL,
  stakeNote,
  standing,
  TYPED,
  WIDE,
} from "./look.ts";
import type { Court } from "./schemas.ts";

/** Resolves the verified display name from the bound Profile space. */
function profileName(profile: Court["profile"], principal: Principal): string {
  if (profile === undefined || isUnavailable(profile.profile)) return "";
  const record = profile.profile;
  return record !== undefined &&
      principalOf(record.principal, "represents-principal") === principal
    ? record.displayName
    : "";
}

export const OatMilkCourt = pattern((s: PatternState<Court>, { viewer }) => {
  const { people, cases, seats, citations, opinions, book } = s;
  const me = people.find((p) => p.principal === viewer);
  const owns = myRole() === "owner";
  const name = profileName(s.profile, viewer);
  const keepers = people.filter((p) => p.keeper).map((p) => p.name)
    .join(" and ");
  const duty = seats.find((x) =>
    x.juror === me && !x.voted && x.trial.stage === 2
  )?.trial;
  const trial = cases.find((c) => c.number === s.chosen) ?? duty ??
    cases.findLast((c) => c.stage !== 3) ?? cases.at(-1);
  const jury = seats.filter((x) => x.trial === trial);
  const mine = jury.find((x) => x.juror === me);
  const inside = jury.filter((x) => x.voted).length;
  const reasons = opinions.filter((o) => o.trial === trial);
  const cited = citations.filter((c) => c.trial === trial);
  const loser = trial === undefined
    ? undefined
    : trial.guilty
    ? trial.accused
    : trial.accuser;
  const free = people.filter((p) =>
    !p.keeper && p !== me && p !== s.suspect
  ).length;
  const enter = swearIn(s);
  const keep = keepCourt(s);
  const show = look(s);
  const pick = suspectOne(s);
  const ask = askFor(s);
  const quote = cite(s);
  const unseal = breakSeal(s);
  const answer = plead(s);
  const seal = vote(s);
  const unvote = takeBack(s);
  const reveal = openEnvelopes(s);
  const paid = settle(s);
  const tried = cases.filter((c) => c.stage === 3);
  return {
    name: "The Oat Milk Court",
    people,
    cases,
    book,
    seats: seats.map((x) => ({
      title: x.trial.title,
      juror: x.juror.name,
      place: x.place,
      voted: x.voted,
    })),
    opinions: opinions.map((o) => ({
      title: o.trial.title,
      name: o.name,
      place: o.place,
      guilty: o.guilty,
      because: o.because,
    })),
    swearIn: enter,
    keepCourt: keep,
    look: show,
    startFiling: startFiling(s),
    stopFiling: stopFiling(s),
    suspectOne: pick,
    suspectNobody: suspectNobody(s),
    describe: describe(s),
    askFor: ask,
    explain: explain(s),
    prepare: prepare(s),
    cite: quote,
    file: file(s),
    breakSeal: unseal,
    plead: answer,
    vote: seal,
    takeBack: unvote,
    openEnvelopes: reveal,
    settle: paid,
    [TITLE]: duty === undefined
      ? "The Oat Milk Court"
      : `Jury duty: ${duty.title}`,
    [UI]: (
      <cf-screen>
        <main style={PAGE}>
          <Head
            line={duty !== undefined
              ? `${me?.name ?? ""}, you are on the jury in ${duty.title}.`
              : cases.some((c) => c.stage === 2)
              ? "The jury is out."
              : "The court is open."}
          />
          <div
            style={`${WIDE};display:flex;flex-wrap:wrap;gap:22px;align-items:flex-start;padding-top:22px`}
          >
            <div style="flex:3 1 560px;min-width:0;display:grid;gap:22px">
              {me === undefined && (
                <section style={`${SLIP};border-left:8px solid #b8321f`}>
                  <h2 style={H2}>
                    {owns ? "Keep this court" : "Swear in"}
                  </h2>
                  <p style="margin:6px 0 12px;max-width:62ch">
                    {owns
                      ? "The space is yours, so you keep the court. You can accuse people and be accused. You never judge."
                      : keepers === ""
                      ? "The owner of this space has to open the court first."
                      : "You promise to judge the carton and not the person. You can then accuse people, be accused, and be drawn for a jury."}
                  </p>
                  {owns && name !== "" && (
                    <button
                      type="button"
                      style={PRESS}
                      onClick={() => keep({ message: name })}
                    >
                      Open the court as {name}
                    </button>
                  )}
                  {!owns && name !== "" && keepers !== "" && (
                    <button
                      type="button"
                      style={PRESS}
                      onClick={() => enter({ message: name })}
                    >
                      Swear in as {name}
                    </button>
                  )}
                  {owns && name === "" && (
                    <cf-message-input
                      placeholder="Your name"
                      buttonText="Open the court"
                      oncf-send={(e) => keep({ message: e.message })}
                    />
                  )}
                  {!owns && name === "" && keepers !== "" && (
                    <cf-message-input
                      placeholder="Your name"
                      buttonText="Swear in"
                      oncf-send={(e) => enter({ message: e.message })}
                    />
                  )}
                </section>
              )}
              {me !== undefined && s.filing
                ? (
                  <section style={PAPER} aria-label="Accuse somebody">
                    <h2 style={`${SLAB};margin:0 0 4px;font-size:30px`}>
                      I accuse
                    </h2>
                    <div
                      style="display:flex;flex-wrap:wrap;gap:8px;margin-bottom:20px"
                      role="group"
                      aria-label="Who did it"
                    >
                      {people.map((p) => (
                        <button
                          type="button"
                          aria-pressed={s.suspect === p}
                          style={`${s.suspect === p ? CHOSEN : QUIET}`}
                          onClick={() => pick({ person: p })}
                        >
                          {p === me ? "Myself" : p.name}
                        </button>
                      ))}
                      <button
                        type="button"
                        aria-pressed={s.suspect === undefined}
                        style={`${s.suspect === undefined ? CHOSEN : QUIET}`}
                        onClick={suspectNobody(s)}
                      >
                        Persons unknown
                      </button>
                    </div>
                    <h3 style={H3}>What happened?</h3>
                    <cf-textarea
                      size="lg"
                      aria-label="What happened"
                      placeholder="Put the oat milk back with nothing in it but hope."
                      rows={2}
                      value={s.charge}
                      oncf-change={writeCharge(s)}
                    />
                    <h3 style={`${H3};margin-top:18px`}>
                      What does the loser do?
                    </h3>
                    <p style={NOTE}>If the jury acquits, that is you.</p>
                    <cf-textarea
                      size="lg"
                      aria-label="What the loser does"
                      placeholder="Buys the next carton."
                      rows={1}
                      value={s.stake}
                      oncf-change={writeStake(s)}
                    />
                    <div style="display:flex;flex-wrap:wrap;gap:8px;margin-top:8px">
                      <button
                        type="button"
                        style={QUIET}
                        onClick={() =>
                          ask({ stake: "Buys the next two cartons." })}
                      >
                        Two cartons
                      </button>
                      <button
                        type="button"
                        style={QUIET}
                        onClick={() =>
                          ask({
                            stake:
                              "Cleans the microwave, including the ceiling.",
                          })}
                      >
                        The microwave
                      </button>
                      <button
                        type="button"
                        style={QUIET}
                        onClick={() =>
                          ask({ stake: "Apologizes to the fern, out loud." })}
                      >
                        The fern
                      </button>
                    </div>
                    <h3 style={`${H3};margin:20px 0 2px`}>
                      Has a court said something about this before?
                    </h3>
                    <p style={`${NOTE};margin-bottom:8px`}>
                      Cite up to three cases. The jury will read them.
                    </p>
                    <div style="display:grid;gap:6px;max-height:300px;overflow-y:auto;padding:2px">
                      {book.toReversed().map((r) => (
                        <button
                          type="button"
                          aria-pressed={s.cited.some((c) => c.rule === r)}
                          style={`display:grid;gap:2px;text-align:left;padding:9px 12px;border-radius:4px;border:2px solid ${
                            s.cited.some((c) => c.rule === r)
                              ? "#1d3557"
                              : "#d8cdb2"
                          };background:${
                            s.cited.some((c) => c.rule === r)
                              ? "#dbe8ee"
                              : "#fffaf0"
                          };color:#1d2b36;font-family:inherit;font-size:16px;cursor:pointer`}
                          onClick={() => quote({ rule: r })}
                        >
                          <strong>{r.title}</strong>
                          <span>{r.holding}</span>
                        </button>
                      ))}
                    </div>
                    <p style={`${NOTE};margin:18px 0 10px`}>
                      {free < 3
                        ? `The court needs three people besides you, the accused and the keeper. ${free} have sworn in.`
                        : `The server draws three of ${free} people when you file.`}
                    </p>
                    <div style="display:flex;flex-wrap:wrap;gap:10px">
                      <button
                        type="button"
                        style={`${PRESS};opacity:${free < 3 ? "0.45" : "1"}`}
                        disabled={free < 3}
                        onClick={file(s)}
                      >
                        File it
                      </button>
                      <button
                        type="button"
                        style={QUIET}
                        onClick={stopFiling(s)}
                      >
                        Let it go for now
                      </button>
                    </div>
                  </section>
                )
                : (
                  <section style={PAPER} aria-label="The case">
                    {trial === undefined
                      ? <NoCase may={me !== undefined} />
                      : (
                        <div>
                          <div style="display:flex;flex-wrap:wrap;gap:4px 20px;justify-content:space-between;align-items:flex-start">
                            <div style="flex:1 1 300px;min-width:0">
                              <p style={`${SMALL};margin:0`}>
                                Case {trial.number}
                              </p>
                              <h2
                                style={`${SLAB};margin:4px 0 10px;font-size:calc(26px + 0.8vw);line-height:1.15`}
                              >
                                {trial.title}
                              </h2>
                              <p
                                style={`${TYPED};margin:0 0 14px;font-size:20px;line-height:1.4;max-width:34em`}
                              >
                                {trial.charge}
                              </p>
                            </div>
                            {trial.stage === 3 && trial.guilty && (
                              <div style="flex:0 1 250px">
                                <GuiltyStamp />
                              </div>
                            )}
                            {trial.stage === 3 && !trial.guilty && (
                              <div style="flex:0 1 330px">
                                <NotGuiltyStamp />
                              </div>
                            )}
                          </div>
                          {trial.stage === 3 && (
                            <div style="margin:4px 0 20px;padding:14px 18px;background:#e6eef1;border-left:8px solid #2a6f97">
                              <p style={`${SMALL};margin:0 0 4px`}>
                                The rule of this case, {trial.tally}
                              </p>
                              <p style="margin:0;font-size:23px;line-height:1.3;font-style:italic">
                                {trial.holding}
                              </p>
                              <p style={`${NOTE};margin-top:4px`}>
                                {trial.by}, for the jury
                              </p>
                            </div>
                          )}
                          <div style="display:grid;grid-template-columns:repeat(auto-fit, minmax(210px, 1fr));gap:12px 26px;margin-bottom:18px">
                            <div>
                              <h3 style={`${SMALL};margin:0 0 2px`}>
                                {trial.accused === undefined
                                  ? "The accused"
                                  : `${trial.accused.name} says`}
                              </h3>
                              <p style="margin:0">
                                {pleaText(
                                  trial.accused !== undefined,
                                  trial.plea,
                                )}
                              </p>
                            </div>
                            <div>
                              <h3 style={`${SMALL};margin:0 0 2px`}>
                                At stake
                              </h3>
                              <p style="margin:0">{trial.stake}</p>
                              <p style={NOTE}>
                                {stakeNote(
                                  trial.stage,
                                  trial.settled,
                                  trial.accuser.name,
                                  loser?.name ?? "",
                                  trial.accuser === trial.accused,
                                )}
                              </p>
                              {trial.stage === 3 && me !== undefined &&
                                (trial.settled === 0 &&
                                    (loser === me || loser === undefined) ||
                                  trial.settled === 1 && loser !== me &&
                                    trial.payer !== me) &&
                                (
                                  <button
                                    type="button"
                                    style={`${QUIET};margin-top:6px`}
                                    onClick={() => paid({ trial })}
                                  >
                                    {trial.settled === 0
                                      ? "It is done"
                                      : "I have seen it"}
                                  </button>
                                )}
                            </div>
                          </div>
                          {me !== undefined && trial.accused === me &&
                            trial.stage !== 3 && (
                            <div style="margin-bottom:20px">
                              <cf-textarea
                                size="lg"
                                aria-label="What you say about it"
                                placeholder="I was going to replace it."
                                rows={2}
                                value={s.plea}
                                oncf-change={writePlea(s)}
                              />
                              <button
                                type="button"
                                style={`${QUIET};margin-top:8px`}
                                onClick={() => answer({ trial })}
                              >
                                {trial.plea === ""
                                  ? "Say this to the jury"
                                  : "Say this instead"}
                              </button>
                            </div>
                          )}
                          {cited.length > 0 && (
                            <div style="margin-bottom:20px">
                              <h3 style={`${SMALL};margin:0 0 6px`}>
                                {trial.accuser.name} cites
                              </h3>
                              <div style="display:grid;gap:8px">
                                {cited.map((c) => (
                                  <div style="border-left:4px solid #d9c294;padding-left:12px">
                                    <strong>{c.rule.title}</strong>
                                    {c.rule.from === ""
                                      ? ""
                                      : `, ${c.rule.from}`}
                                    {trial.stage !== 3
                                      ? ""
                                      : c.rule.guilty === trial.guilty
                                      ? ". Followed."
                                      : ". Not followed."}
                                    <br />
                                    <em>{c.rule.holding}</em>
                                  </div>
                                ))}
                              </div>
                            </div>
                          )}
                          {trial.stage === 1 && (
                            <div style="display:flex;flex-wrap:wrap;gap:10px 22px;align-items:center">
                              <div style="flex:0 1 160px">
                                <Lots />
                              </div>
                              <div style="flex:1 1 260px;min-width:0">
                                <p style="margin:0 0 10px">
                                  The jury is drawn, three of {trial.pool}{" "}
                                  people. The lots stay sealed until somebody
                                  other than {trial.accuser.name}{" "}
                                  breaks the seal.
                                </p>
                                {me !== undefined && trial.accuser !== me && (
                                  <button
                                    type="button"
                                    style={`${PRESS};background:${RED}`}
                                    onClick={() => unseal({ trial })}
                                  >
                                    Break the seal
                                  </button>
                                )}
                              </div>
                            </div>
                          )}
                          {trial.stage === 2 && (
                            <div>
                              <h3 style={`${SMALL};margin:0 0 8px`}>
                                The jury
                              </h3>
                              <div style="display:grid;grid-template-columns:repeat(3, 1fr);gap:12px;max-width:480px">
                                {jury.map((x) => (
                                  <div style="display:grid;justify-items:center;align-items:start;gap:4px;min-width:0;text-align:center">
                                    {x.voted ? <Envelope /> : <Waiting />}
                                    <strong>{x.juror.name}</strong>
                                  </div>
                                ))}
                              </div>
                              <p style="margin:14px 0 10px" role="status">
                                {inside === 3
                                  ? mine === undefined
                                    ? "All envelopes are in."
                                    : "All envelopes are in. Somebody who is not on the jury opens them."
                                  : `${
                                    plural(
                                      inside,
                                      "envelope is",
                                      "envelopes are",
                                    )
                                  } in. Nobody here can see into them.`}
                              </p>
                              {inside === 3 && me !== undefined &&
                                mine === undefined && (
                                <button
                                  type="button"
                                  style={`${PRESS};background:${RED};font-size:20px;min-height:56px`}
                                  onClick={() => reveal({ trial })}
                                >
                                  Open the envelopes
                                </button>
                              )}
                              {mine !== undefined && !mine.voted && (
                                <div style="padding:16px 18px;background:#f1dfb8;border-radius:4px">
                                  <h3 style={H2}>Your vote</h3>
                                  <p style="margin:4px 0 8px">
                                    Write why. If you are the first with the
                                    majority, this sentence becomes the law. The
                                    clerk returns an envelope without a reason.
                                  </p>
                                  <cf-textarea
                                    size="lg"
                                    aria-label="Why"
                                    placeholder="There is no such thing as one minute."
                                    rows={2}
                                    value={s.because}
                                    oncf-change={writeBecause(s)}
                                  />
                                  <div style="display:flex;flex-wrap:wrap;gap:10px;margin-top:10px">
                                    <button
                                      type="button"
                                      style={`${PRESS};background:${RED}`}
                                      onClick={() =>
                                        seal({ trial, guilty: true })}
                                    >
                                      Seal it: guilty
                                    </button>
                                    <button
                                      type="button"
                                      style={`${PRESS};background:${GREEN}`}
                                      onClick={() =>
                                        seal({ trial, guilty: false })}
                                    >
                                      Seal it: not guilty
                                    </button>
                                  </div>
                                </div>
                              )}
                              {mine !== undefined && mine.voted && (
                                <button
                                  type="button"
                                  style={QUIET}
                                  onClick={() => unvote({ trial })}
                                >
                                  Take my envelope back
                                </button>
                              )}
                            </div>
                          )}
                          {trial.stage === 3 && (
                            <div style="display:grid;grid-template-columns:repeat(auto-fit, minmax(210px, 1fr));gap:12px">
                              {reasons.map((o) => (
                                <div
                                  style={`padding:12px 14px;background:#f8ebcd;border-top:6px solid ${
                                    o.guilty ? RED : GREEN
                                  }`}
                                >
                                  <div style="display:flex;justify-content:space-between;gap:10px;align-items:baseline">
                                    <strong>{o.name}</strong>
                                    <span
                                      style={`${SMALL};color:${
                                        o.guilty ? RED : GREEN
                                      }`}
                                    >
                                      {o.guilty ? "Guilty" : "Not guilty"}
                                    </span>
                                  </div>
                                  <p style={`${TYPED};margin:6px 0 0`}>
                                    {o.because}
                                  </p>
                                </div>
                              ))}
                            </div>
                          )}
                          {trial.stage === 2 && (
                            <div style="margin-top:16px">
                              <Secrecy keepers={keepers} />
                            </div>
                          )}
                        </div>
                      )}
                  </section>
                )}
            </div>
            <aside style="flex:1 1 300px;min-width:0;display:grid;gap:18px">
              {me !== undefined && (
                <section style={SLIP}>
                  <div style="display:flex;gap:12px;align-items:center;margin-bottom:12px">
                    <Initial name={me.name} />
                    <div>
                      <strong>{me.name}</strong>
                      <p style={NOTE}>
                        {me.keeper ? "Keeper of the court" : "Sworn in"}
                      </p>
                    </div>
                  </div>
                  {!s.filing && (
                    <button
                      type="button"
                      style={`${PRESS};width:100%`}
                      onClick={startFiling(s)}
                    >
                      Accuse somebody
                    </button>
                  )}
                </section>
              )}
              {cases.length > 0 && (
                <nav style={SLIP} aria-label="Docket">
                  <SideHead text="Docket" />
                  <div style="display:grid;gap:4px">
                    {cases.toReversed().map((c) => (
                      <button
                        type="button"
                        aria-pressed={trial === c && !s.filing}
                        style={`display:grid;gap:1px;min-height:44px;padding:8px 10px;text-align:left;border:0 solid #1d3557;border-left:${
                          trial === c && !s.filing ? "5px" : "0px"
                        } solid #1d3557;border-radius:3px;background:${
                          trial === c && !s.filing ? "#dbe8ee" : "#fffaf0"
                        };color:#1d2b36;font-family:inherit;font-size:16px;cursor:pointer`}
                        onClick={() => show({ number: c.number })}
                      >
                        <strong>{c.title}</strong>
                        <span
                          style={`font-size:15px;color:${
                            c.stage !== 3 ? "#4d616e" : c.guilty ? RED : GREEN
                          }`}
                        >
                          {seats.some((x) =>
                              x.trial === c && x.juror === me && !x.voted &&
                              c.stage === 2
                            )
                            ? "Waiting for your envelope"
                            : progress(
                              c.stage,
                              !seats.some((x) => x.trial === c && !x.voted),
                              c.guilty,
                              c.tally,
                            )}
                        </span>
                      </button>
                    ))}
                  </div>
                </nav>
              )}
            </aside>
          </div>
          <div
            style={`${WIDE};display:flex;flex-wrap:wrap;gap:22px;align-items:flex-start;padding-top:36px;padding-bottom:50px`}
          >
            <section style="flex:3 1 560px;min-width:0">
              <BookHead count={book.length} />
              <div style="display:grid;grid-template-columns:repeat(auto-fill, minmax(260px, 1fr));gap:16px">
                {book.toReversed().map((r) => (
                  <article
                    style={`${SLIP};display:flex;flex-direction:column`}
                  >
                    <h3 style={H3}>{r.title}</h3>
                    <p style={NOTE}>
                      {r.from === ""
                        ? `Case ${r.number}`
                        : `${r.from}, ${r.year}`}
                      {`, ${r.guilty ? "guilty" : "not guilty"}, ${r.tally}`}
                    </p>
                    <p style={`${TYPED};margin:8px 0;font-size:15.5px`}>
                      {r.charge}
                    </p>
                    <p style="margin:0 0 10px;font-size:20px;line-height:1.3;font-style:italic">
                      {r.holding}
                    </p>
                    <p style={`${NOTE};margin-top:auto`}>
                      {r.cites === "" ? "" : `Cites ${r.cites}. `}
                      {standing(r.followed, r.doubted)}. {r.outcome}
                    </p>
                  </article>
                ))}
              </div>
            </section>
            <div style="flex:1 1 300px;min-width:0">
              <Facts
                tried={tried.length}
                guilty={tried.filter((c) => c.guilty).length}
                sealed={seats.filter((x) => x.voted && x.trial.stage === 2)
                  .length}
                rules={book.length}
                owed={tried.filter((c) => c.settled !== 2).length}
                most="oats, water, resentment"
              />
            </div>
          </div>
          <cf-url-param
            name="case"
            value={s.chosen === 0 ? "" : `${s.chosen}`}
            oncf-change={lookUp(s)}
          />
        </main>
      </cf-screen>
    ),
  };
});

export default OatMilkCourt;
