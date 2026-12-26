/** @jsxImportSource @commonfabric/pattern-language */

/**
 * The page of one plant. It lives in the space of the plant's owner and is
 * linked with the page of the plant it was cut from and with the pages of its
 * own cuttings. Together these pages show one family, and advice passes down
 * the line. Each owner decides what the relatives see.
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

import { inWords, monthOf } from "./dates.ts";
import { Family, Portrait, Relative } from "./family.tsx";
import { Alarm, Givers, Head, Tags } from "./facts.tsx";
import {
  adopt,
  ask,
  bloom,
  choosePot,
  cut,
  cutFor,
  disown,
  follow,
  link,
  look,
  mourn,
  offer,
  pass,
  prepare,
  recognize,
  recover,
  reopen,
  rooted,
  settle,
  suspect,
  take,
  uncut,
  warn,
  writeAdvice,
  writeName,
  writeTown,
  writeWords,
} from "./handlers.ts";
import { CARD, H2, H3, NOTE, PAGE, PRESS, QUIET, ROW, WIDE } from "./look.ts";
import { layout, owned, short, step } from "./plate.ts";
import {
  ancestors,
  bare,
  DEPTH,
  find,
  living,
  nameOf,
  PLACES,
  record,
  sound,
  steps,
  towns,
} from "./record.ts";
import type { Cut, Plant } from "./schemas.ts";
import { Cuttings, Sign, Trouble } from "./owner.tsx";

/** Resolves the verified display name from the bound Profile space. */
function profileName(profile: Plant["profile"], principal: Principal): string {
  if (profile === undefined || isUnavailable(profile.profile)) return "";
  const known = profile.profile;
  return known !== undefined &&
      principalOf(known.principal, "represents-principal") === principal
    ? known.displayName
    : "";
}

/** One of the identifiers that `prepare` stored. */
function idAt(ids: string, n: number): number {
  return Number(ids.split(",").at(n) ?? "0");
}

/** The records of all cuttings except the one at `place`, with their branches. */
function beside(cuts: readonly Cut[], path: string, place: number): string {
  return cuts.filter((c) => c.place !== place).map((c) => {
    const text = c.page?.branch;
    return text === undefined || isUnavailable(text)
      ? bare(`${path}${c.place}`, c.on)
      : sound(text, `${path}${c.place}`);
  }).join("");
}

export default pattern((s: PatternState<Plant>, { viewer, utcDay }) => {
  const now = monthOf(utcDay);
  const owns = myRole() === "owner";
  const { path, mother, cuts } = s;
  const own = record({
    path,
    started: s.started,
    ended: s.ended,
    since: s.since,
    level: s.level,
    gives: s.gives,
    pot: s.pot,
    blooms: s.blooms,
    page: true,
    pest: s.pest,
    name: s.name,
    town: s.town,
    advice: s.advice,
  });
  const branch = own + beside(cuts, path, 0);
  // The mother leaves out this plant and what was cut from it. Reading that
  // there would lead back to this page.
  const slip = Number(path.slice(-1));
  const rest = mother === undefined
    ? s.tag
    : slip === 1
    ? mother.except1
    : slip === 2
    ? mother.except2
    : slip === 3
    ? mother.except3
    : slip === 4
    ? mother.except4
    : slip === 5
    ? mother.except5
    : slip === 6
    ? mother.except6
    : slip === 7
    ? mother.except7
    : mother.except8;
  const line = ancestors(rest, path);
  const text = rest + branch;

  const relatives = living(text) - (s.ended === "" ? 1 : 0);
  const places = towns(text);
  const person = profileName(s.profile, viewer);
  const chosen = s.chosen === "?" ? path : s.chosen;
  const one = find(text, chosen);
  const way = step(path, chosen);
  const title = s.name !== ""
    ? `${owned(short(s.name))} begonia`
    : s.town !== ""
    ? `A begonia in ${s.town}`
    : "A begonia";
  const select = look(s);
  const start = take(s);
  const pot = choosePot(s);
  const save = settle(s);
  const flower = bloom(s);
  const allow = offer(s);
  const which = suspect(s);
  const alarm = warn(s);
  const death = mourn(s);
  const give = cutFor(s);
  const undo = uncut(s);
  const yes = recognize(s);
  const no = disown(s);
  const tell = pass(s);
  const wish = ask(s);
  const snip = cut(s);
  const free = cuts.filter((c) =>
    c.page === undefined &&
    !s.claims.some((x) => x.cut === c && x.by === viewer)
  );
  const picked = free.find((c) => c.place === s.cutting);
  const waiting = s.asks.find((a) => a.by === viewer && !a.answered);
  const answered = s.asks.some((a) => a.by === viewer && a.answered);
  return {
    name: s.name,
    path,

    /** What the page says about the family, for a pattern that shows a plant. */
    relatives,
    towns: places,
    branch,
    except1: rest + own + beside(cuts, path, 1),
    except2: rest + own + beside(cuts, path, 2),
    except3: rest + own + beside(cuts, path, 3),
    except4: rest + own + beside(cuts, path, 4),
    except5: rest + own + beside(cuts, path, 5),
    except6: rest + own + beside(cuts, path, 6),
    except7: rest + own + beside(cuts, path, 7),
    except8: rest + own + beside(cuts, path, 8),

    /** What only the owner may read: who asks, and who made a page. */
    letters: owns ? s.letters : [],
    claims: owns ? s.claims : [],
    look: select,
    take: start,
    follow: follow(s),
    writeName: writeName(s),
    writeTown: writeTown(s),
    writeAdvice: writeAdvice(s),
    writeWords: writeWords(s),
    choosePot: pot,
    reopen: reopen(s),
    settle: save,
    pass: tell,
    bloom: flower,
    offer: allow,
    suspect: which,
    warn: alarm,
    recover: recover(s),
    mourn: death,
    cut: snip,
    cutFor: give,
    uncut: undo,
    ask: wish,
    rooted: rooted(s),
    recognize: yes,
    disown: no,
    adopt: adopt(s),
    link: link(s),
    prepare: prepare(s),
    [TITLE]: title,
    [UI]: (
      <cf-screen>
        <main style={PAGE}>
          <Alarm line={line + own} mine={path} />
          <div
            style={`${WIDE};display:flex;flex-wrap:wrap;gap:calc(14px + 2vw);align-items:flex-end;padding-top:22px;padding-bottom:26px`}
          >
            <div style="flex:0 1 330px;min-width:210px">
              <Portrait
                started={s.started}
                ended={s.ended}
                now={now}
                pot={owns ? s.myPot : s.pot}
                blooms={s.blooms}
                label={title}
              />
            </div>
            <div style="flex:1 1 420px;min-width:0;padding-bottom:14px">
              <Head
                line={line + own}
                mine={path}
                title={title}
                alive={relatives}
                count={places}
              />
              {mother !== undefined && (
                <p style="margin:12px 0 0">
                  <a href={mother}>Visit the plant it was cut from</a>
                </p>
              )}
              {mother === undefined && path !== "" && (
                <p style={`${NOTE};margin-top:12px`}>
                  Only the line of ancestors is known here, as it was on the day
                  this page was made. The other relatives appear when the page
                  is linked with the plant it was cut from.
                </p>
              )}
              {owns && !s.signed && (
                <p style="margin:14px 0 0">
                  <strong>Relatives see nothing about your plant yet.</strong>
                  {" "}
                  Decide further down what to show them.
                </p>
              )}
              {owns && s.ended === "" && s.level === 2 && (
                <p style={`${ROW};margin-top:14px`}>
                  <button
                    type="button"
                    aria-pressed={s.blooms}
                    onClick={() =>
                      flower({ blooms: !s.blooms })}
                    style={QUIET}
                  >
                    {s.blooms ? "It has stopped flowering" : "It is in flower"}
                  </button>
                </p>
              )}
            </div>
          </div>

          {s.ended !== "" && (
            <Givers
              places={s.places}
              text={text}
              mine={path}
              look={select}
            />
          )}

          <section style={`${WIDE};padding-bottom:30px`}>
            <h2 style={H2}>The family</h2>
            <p style={`${NOTE};margin:2px 0 12px`}>
              Every shoot starts in the year of its cutting. The light line is
              the way back from this plant to the first one.
            </p>
            <Family
              places={s.places}
              drawn={layout(text, path)}
              mine={path}
              now={now}
              chosen={chosen}
              look={select}
            />
            {one !== "" && (
              <div
                role="status"
                style={`${CARD};display:flex;flex-wrap:wrap;gap:22px;align-items:center;margin-top:14px`}
              >
                <Relative r={one} mine={path} now={now} />
                <div style="flex:1 1 200px">
                  {way === -1 && mother !== undefined && (
                    <p style="margin:12px 0 0">
                      <a href={mother}>
                        {steps(path, chosen) === 1
                          ? "Go to its page"
                          : `Walk there: its page is ${
                            steps(path, chosen)
                          } plants away, and the first is ${
                            short(nameOf(find(line, path.slice(0, -1))))
                          }`}
                      </a>
                    </p>
                  )}
                  {cuts.map((c) =>
                    c.page !== undefined && c.place === way && (
                      <p style="margin:12px 0 0">
                        <a href={c.page}>
                          {steps(path, chosen) === 1
                            ? "Go to its page"
                            : `Walk there: its page is ${
                              steps(path, chosen)
                            } plants away`}
                        </a>
                      </p>
                    )
                  )}
                </div>
              </div>
            )}
          </section>

          <section style={`${WIDE};padding-bottom:34px`}>
            <h2 style={H2}>Advice passed down with it</h2>
            <Tags
              places={s.places}
              line={line}
              advice={s.advice}
              title={title}
            />
            {owns && (
              <div style="margin-top:18px;max-width:640px">
                <label style="display:block">
                  <span style={H3}>What do you add for its cuttings?</span>
                  <cf-input
                    value={s.myAdvice}
                    oncf-change={writeAdvice(s)}
                    placeholder="One line that you know from living with it"
                  />
                </label>
                <p style={`${ROW};margin-top:10px`}>
                  <button
                    type="button"
                    onClick={() => tell({ down: true })}
                    style={PRESS}
                  >
                    Pass it down
                  </button>
                  {s.advice !== "" && (
                    <button
                      type="button"
                      onClick={() => tell({ down: false })}
                      style={QUIET}
                    >
                      Take it back
                    </button>
                  )}
                  <span style={NOTE}>The whole family can read it.</span>
                </p>
              </div>
            )}
          </section>

          {owns && (
            <div
              style={`${WIDE};display:grid;grid-template-columns:repeat(auto-fit, minmax(300px, 1fr));gap:20px;align-items:start;padding-bottom:50px`}
            >
              <section style={CARD}>
                <h2 style={H2}>What relatives see</h2>
                {(!s.signed || s.settling) && (
                  <div style="display:grid;gap:14px;margin:10px 0 14px">
                    {person !== "" && (
                      <p style="margin:0">
                        Your name comes from your profile:{" "}
                        <strong>{person}</strong>
                      </p>
                    )}
                    {person === "" && (
                      <label style="display:block">
                        <span style={H3}>Your name</span>
                        <cf-input
                          value={s.myName}
                          oncf-change={writeName(s)}
                        />
                      </label>
                    )}
                    <label style="display:block">
                      <span style={H3}>Its town</span>
                      <cf-input
                        value={s.myTown}
                        oncf-change={writeTown(s)}
                      />
                    </label>
                  </div>
                )}
                <Sign
                  level={s.level}
                  name={s.name}
                  town={s.town}
                  open={s.signed && !s.settling}
                  person={person}
                  myTown={s.myTown}
                  myPot={s.myPot}
                  choosePot={pot}
                  reopen={reopen(s)}
                  settle={save}
                />
              </section>
              <section style={CARD}>
                <h2 style={H2}>Its cuttings</h2>
                <Cuttings
                  cuts={cuts}
                  letters={s.letters}
                  claims={s.claims}
                  notes={s.notes}
                  cutFor={give}
                  recognize={yes}
                  disown={no}
                  uncut={undo}
                />
                {s.ended === "" && cuts.length < PLACES &&
                  path.length < DEPTH && (
                  <div style="margin-top:14px">
                    <h3 style={H3}>Take a cutting for</h3>
                    <cf-message-input
                      aria-label="Take a cutting for"
                      placeholder="A name that only you will see"
                      buttonText="Cut"
                      oncf-send={(e) => snip({ message: e.message })}
                    />
                  </div>
                )}
                {s.ended === "" && (
                  <p style={`${ROW};margin-top:14px`}>
                    <button
                      type="button"
                      aria-pressed={s.gives}
                      onClick={() => allow({ gives: !s.gives })}
                      style={QUIET}
                    >
                      {s.gives
                        ? "Stop giving cuttings"
                        : "Tell the family that I give cuttings"}
                    </button>
                  </p>
                )}
              </section>

              <Trouble
                pest={s.pest}
                since={s.since}
                ended={s.ended}
                pestDraft={s.pestDraft}
                suspect={which}
                warn={alarm}
                recover={recover(s)}
                mourn={death}
              />
            </div>
          )}

          {!owns && (
            <div
              style={`${WIDE};display:grid;grid-template-columns:repeat(auto-fit, minmax(300px, 1fr));gap:20px;align-items:start;padding-bottom:50px`}
            >
              {s.claims.filter((c) => c.by === viewer).map((c) => (
                <section style={CARD}>
                  <h2 style={H2}>Your cutting has a page</h2>
                  <p style="margin:8px 0 0">
                    <a href={c.page}>Go to your plant</a>
                  </p>
                  {!c.known && (
                    <p style={`${NOTE};margin-top:8px`}>
                      It joins the family drawing when the owner of this plant
                      recognizes it.
                    </p>
                  )}
                </section>
              ))}
              {free.length > 0 && s.seed !== "" && (
                <section style={CARD}>
                  <h2 style={H2}>Did you get a cutting of it?</h2>
                  {picked === undefined && (
                    <div>
                      <p style="margin:6px 0 10px">
                        Make a page for your plant. It will be yours, in a space
                        of your own.
                      </p>
                      <div style={ROW}>
                        {free.map((c) => (
                          <button
                            type="button"
                            onClick={() => start({ place: c.place })}
                            style={QUIET}
                          >
                            Cutting {c.place}, {inWords(c.on)}
                          </button>
                        ))}
                      </div>
                    </div>
                  )}
                  {picked !== undefined && (
                    <div>
                      <p style="margin:6px 0 10px">
                        Yours is cutting {picked.place}, taken in{" "}
                        {inWords(picked.on)}. The button makes a page for it in
                        a new space that belongs to you. It takes the advice of
                        all its ancestors along. Relatives see nothing about you
                        until you decide what to show. A window with technical
                        details asks you to confirm.
                      </p>
                      <cf-space-act
                        act="create"
                        root={s.seed}
                        verb="rooted"
                        bindings={[
                          {
                            id: idAt(s.ids, 0),
                            value: `${path}${picked.place}`,
                          },
                          {
                            id: idAt(s.ids, 1),
                            value: picked.on,
                          },
                          {
                            id: idAt(s.ids, 2),
                            value: line + own,
                          },
                          { id: idAt(s.ids, 3), value: s.seed },
                          { id: idAt(s.ids, 4), value: s.ids },
                        ]}
                        subjects={[{ role: "writer", subject: "everyone" }]}
                      />
                      <p style={`${ROW};margin-top:10px`}>
                        <button
                          type="button"
                          onClick={() => start({ place: 0 })}
                          style={QUIET}
                        >
                          It is another one
                        </button>
                      </p>
                    </div>
                  )}
                </section>
              )}
              {s.gives && s.ended === "" && (
                <section style={CARD}>
                  <h2 style={H2}>Would you like a cutting?</h2>
                  {waiting !== undefined && (
                    <p style="margin:8px 0 0">
                      You have asked. The owner sees it on this page.
                    </p>
                  )}
                  {waiting === undefined && answered && (
                    <p style="margin:8px 0 0">
                      A cutting was taken for you. Once you have it, make its
                      page here.
                    </p>
                  )}
                  {waiting === undefined && !answered && (
                    <div style="display:grid;gap:12px;margin-top:8px">
                      <p style="margin:0">
                        {person === ""
                          ? "You have no profile, so sign with your name. "
                          : `You ask as ${person}. `}
                        Only the owner is shown what you write. Others can see
                        that your key has asked.
                      </p>
                      {person === "" && (
                        <label style="display:block">
                          <span style={H3}>Your name</span>
                          <cf-input
                            value={s.myName}
                            oncf-change={writeName(s)}
                          />
                        </label>
                      )}
                      <label style="display:block">
                        <span style={H3}>Where would it live?</span>
                        <cf-input value={s.words} oncf-change={writeWords(s)} />
                      </label>
                      <p style={ROW}>
                        <button
                          type="button"
                          onClick={() => wish({ person })}
                          style={PRESS}
                        >
                          Ask for a cutting
                        </button>
                      </p>
                    </div>
                  )}
                </section>
              )}
            </div>
          )}
          <cf-url-param
            name="cutting"
            value={s.cutting === 0 ? "" : `${s.cutting}`}
            oncf-change={follow(s)}
          />
        </main>
      </cf-screen>
    ),
  };
});
