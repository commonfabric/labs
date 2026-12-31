/** @jsxImportSource @commonfabric/pattern-language */

/** What only the owner of a plant sees: its signature and its troubles. */

import {
  pattern,
  type PatternState,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";

import {
  BareTip,
  BloomTip,
  BluePot,
  ClayPot,
  Jar,
  Mug,
  Tin,
  YoungTip,
} from "./pots.tsx";
import type { Claim, Cut, Letter, Note } from "./schemas.ts";
import { inWords } from "./dates.ts";
import { CARD, H2, H3, NOTE, PRESS, QUIET, ROW } from "./look.ts";

function potButton(chosen: boolean): string {
  return `width:62px;height:58px;overflow:hidden;position:relative;cursor:pointer;border-radius:12px;background:#ffffff;border:${
    chosen ? "3px solid #1c5444" : "1px solid #d9b9bf"
  }`;
}

/** Decides what relatives see. */
export const Sign = pattern((
  s: PatternState<{
    level: number;
    name: string;
    town: string;

    /** Whether the owner has decided. */
    open: boolean;
    person: string;

    /** What the server has of the text field, which can differ from it. */
    myTown: string;
    myPot: number;
    choosePot: Verb<{ pot: number }>;
    reopen: Verb<{ settling: boolean }>;
    settle: Verb<{ level: number; person: string }>;
  }>,
) => {
  return {
    [UI]: (
      <div>
        {s.open && (
          <div>
            <p style="margin:8px 0 12px">
              {s.level === 2
                ? `Your name ${s.name}, ${s.town}, the pot and the flowers.`
                : s.level === 1
                ? `Only that it lives in ${s.town}.`
                : "Only a bare shoot with the month of the cutting."}
            </p>
            <button
              type="button"
              onClick={() => s.reopen({ settling: true })}
              style={QUIET}
            >
              Change it
            </button>
          </div>
        )}
        {!s.open && (
          <div style="display:grid;gap:14px;margin-top:10px">
            <div role="group" aria-label="Its pot">
              <div style={ROW}>
                <h3 style={H3}>Its pot</h3>
                <span data-pending-output="pot" style={NOTE}>
                  {s.myPot === 0
                    ? "Clay pot"
                    : s.myPot === 1
                    ? "Jam jar"
                    : s.myPot === 2
                    ? "Mug"
                    : s.myPot === 3
                    ? "Tea tin"
                    : "Blue pot"}
                </span>
              </div>
              <div style="display:flex;flex-wrap:wrap;gap:8px;margin-top:6px">
                <button
                  type="button"
                  aria-label="Clay pot"
                  aria-pressed={s.myPot === 0}
                  data-pending-group="pot"
                  data-pending-pressed="true"
                  data-pending-rest="false"
                  data-pending-text="Clay pot"
                  onClick={() => s.choosePot({ pot: 0 })}
                  style={potButton(s.myPot === 0)}
                >
                  <span style="position:absolute;left:-26px;bottom:2px;width:110px">
                    <ClayPot />
                  </span>
                </button>
                <button
                  type="button"
                  aria-label="Jam jar"
                  aria-pressed={s.myPot === 1}
                  data-pending-group="pot"
                  data-pending-pressed="true"
                  data-pending-rest="false"
                  data-pending-text="Jam jar"
                  onClick={() => s.choosePot({ pot: 1 })}
                  style={potButton(s.myPot === 1)}
                >
                  <span style="position:absolute;left:-26px;bottom:2px;width:110px">
                    <Jar />
                  </span>
                </button>
                <button
                  type="button"
                  aria-label="Mug"
                  aria-pressed={s.myPot === 2}
                  data-pending-group="pot"
                  data-pending-pressed="true"
                  data-pending-rest="false"
                  data-pending-text="Mug"
                  onClick={() => s.choosePot({ pot: 2 })}
                  style={potButton(s.myPot === 2)}
                >
                  <span style="position:absolute;left:-26px;bottom:2px;width:110px">
                    <Mug />
                  </span>
                </button>
                <button
                  type="button"
                  aria-label="Tea tin"
                  aria-pressed={s.myPot === 3}
                  data-pending-group="pot"
                  data-pending-pressed="true"
                  data-pending-rest="false"
                  data-pending-text="Tea tin"
                  onClick={() => s.choosePot({ pot: 3 })}
                  style={potButton(s.myPot === 3)}
                >
                  <span style="position:absolute;left:-26px;bottom:2px;width:110px">
                    <Tin />
                  </span>
                </button>
                <button
                  type="button"
                  aria-label="Blue pot"
                  aria-pressed={s.myPot === 4}
                  data-pending-group="pot"
                  data-pending-pressed="true"
                  data-pending-rest="false"
                  data-pending-text="Blue pot"
                  onClick={() => s.choosePot({ pot: 4 })}
                  style={potButton(s.myPot === 4)}
                >
                  <span style="position:absolute;left:-26px;bottom:2px;width:110px">
                    <BluePot />
                  </span>
                </button>
              </div>
            </div>
            <div
              role="group"
              aria-label="What relatives see"
              style="display:grid;gap:8px"
            >
              <button
                type="button"
                onClick={() => s.settle({ level: 2, person: s.person })}
                style="display:flex;gap:12px;align-items:center;text-align:left;border:1.5px solid #1c5444;border-radius:12px;background:#fffafa;color:#1d2b27;padding:8px 12px;font-family:inherit;font-size:17px;cursor:pointer"
              >
                <span style="flex:0 0 46px;background:#12302a;border-radius:8px;padding:4px">
                  <BloomTip />
                </span>
                <span>
                  <strong>Show it.</strong> Your name,{" "}
                  {s.myTown === "" ? "the town" : s.myTown}, the pot and the
                  flowers.
                </span>
              </button>
              <button
                type="button"
                onClick={() => s.settle({ level: 1, person: s.person })}
                style="display:flex;gap:12px;align-items:center;text-align:left;border:1.5px solid #1c5444;border-radius:12px;background:#fffafa;color:#1d2b27;padding:8px 12px;font-family:inherit;font-size:17px;cursor:pointer"
              >
                <span style="flex:0 0 46px;background:#12302a;border-radius:8px;padding:4px">
                  <YoungTip />
                </span>
                <span>
                  <strong>
                    Only the town{s.myTown === "" ? "" : `, ${s.myTown}`}.
                  </strong>{" "}
                  A leaf without a name.
                </span>
              </button>
              <button
                type="button"
                onClick={() => s.settle({ level: 0, person: s.person })}
                style="display:flex;gap:12px;align-items:center;text-align:left;border:1.5px solid #1c5444;border-radius:12px;background:#fffafa;color:#1d2b27;padding:8px 12px;font-family:inherit;font-size:17px;cursor:pointer"
              >
                <span style="flex:0 0 46px;background:#12302a;border-radius:8px;padding:4px">
                  <BareTip />
                </span>
                <span>
                  <strong>Nothing.</strong> A bare shoot, and since when.
                </span>
              </button>
            </div>
          </div>
        )}
        <p style={`${NOTE};margin-top:14px`}>
          Whatever you choose, the space of this page tells its visitors which
          key owns it, and a public profile can belong to that key. Advice and
          insects are always shown.
        </p>
      </div>
    ),
  };
});

/** One cutting, for whom it was taken, and the page somebody made for it. */
const Cutting = pattern((
  s: PatternState<{
    cut: Cut;
    claims: Claim[];
    notes: Note[];
    recognize: Verb<{ claim: Claim }>;
    disown: Verb<{ claim: Claim }>;
    uncut: Verb<{ cut: Cut }>;
  }>,
) => ({
  [UI]: (
    <div style="margin-top:10px;border-top:1px solid #ecd9dc;padding-top:10px">
      <p style="margin:0">
        <strong>Cutting {s.cut.place}</strong>, {inWords(s.cut.on)}
        {s.notes.filter((n) => n.cut === s.cut).map((n) => (
          <span>, for {n.to}</span>
        ))}
      </p>
      {s.claims.filter((x) => x.cut === s.cut && !x.known).map((x) => (
        <div style="margin-top:8px;background:#f7ecd9;border-radius:12px;padding:12px 14px">
          <p style="margin:0">
            Somebody made a page for this one.{" "}
            <a href={x.page}>Look at the page</a>
          </p>
          <p style={`${ROW};margin-top:8px`}>
            <button
              type="button"
              onClick={() => s.recognize({ claim: x })}
              style={PRESS}
            >
              Yes, that is it
            </button>
            <button
              type="button"
              onClick={() => s.disown({ claim: x })}
              style={QUIET}
            >
              No
            </button>
          </p>
        </div>
      ))}
      {s.cut.page === undefined && !s.claims.some((x) => x.cut === s.cut) && (
        <p style={`${ROW};margin-top:6px`}>
          <span style={NOTE}>
            No page yet. Send the link of this page and add
            {` #cutting=${s.cut.place}`}
          </span>
          <button
            type="button"
            onClick={() =>
              s.uncut({ cut: s.cut })}
            style={QUIET}
          >
            It did not root
          </button>
        </p>
      )}
    </div>
  ),
}));

/** The cuttings, who asked for one, and who made a page for one. */
export const Cuttings = pattern((
  s: PatternState<{
    cuts: Cut[];
    letters: Letter[];
    claims: Claim[];
    notes: Note[];
    cutFor: Verb<{ letter: Letter }>;
    recognize: Verb<{ claim: Claim }>;
    disown: Verb<{ claim: Claim }>;
    uncut: Verb<{ cut: Cut }>;
  }>,
) => ({
  [UI]: (
    <div>
      {s.letters.map((l) =>
        !l.answered && (
          <div style="margin-top:12px;background:#f7ecd9;border-radius:12px;padding:12px 14px">
            <p style="margin:0">
              <strong>{l.name}</strong> would like one. {l.words}
            </p>
            <p style={`${ROW};margin-top:8px`}>
              <button
                type="button"
                onClick={() => s.cutFor({ letter: l })}
                style={PRESS}
              >
                Cut one for {l.name}
              </button>
            </p>
          </div>
        )
      )}
      {s.cuts.map((c) => (
        <Cutting
          cut={c}
          claims={s.claims}
          notes={s.notes}
          recognize={s.recognize}
          disown={s.disown}
          uncut={s.uncut}
        />
      ))}
    </div>
  ),
}));

/** Tells the family about insects and about the end of the plant. */
export const Trouble = pattern((
  s: PatternState<{
    pest: string;
    since: string;
    ended: string;
    pestDraft: string;
    suspect: Verb<{ pest: string }>;
    warn: Verb<{ pest: string; months: number }>;
    recover: Verb<{ gone: boolean }>;
    mourn: Verb<{ dead: boolean }>;
  }>,
) => {
  const pests = ["mealybugs", "spider mites", "thrips", "fungus gnats"];
  const sinces = [
    { months: 0, words: "this month" },
    { months: 3, words: "three months ago" },
    { months: 7, words: "seven months ago" },
    { months: 12, words: "a year ago" },
  ];
  return {
    [UI]: (
      <section style={CARD}>
        <h2 style={H2}>When something is wrong</h2>
        {s.pest !== "" && (
          <div style="margin-top:8px">
            <p style="margin:0">
              It has {s.pest} since{" "}
              {inWords(s.since)}. Everybody whose line was cut from it after
              that sees a warning.
            </p>
            <p style={`${ROW};margin-top:10px`}>
              <button
                type="button"
                onClick={() => s.recover({ gone: true })}
                style={QUIET}
              >
                They are gone
              </button>
            </p>
          </div>
        )}
        {s.pest === "" && s.ended === "" && (
          <div style="margin-top:8px">
            <p style="margin:0">Which insects do you see?</p>
            <div style={`${ROW};margin-top:8px`}>
              {pests.map((p) => (
                <button
                  type="button"
                  aria-pressed={s.pestDraft === p}
                  onClick={() => s.suspect({ pest: p })}
                  style={`${s.pestDraft === p ? PRESS : QUIET}`}
                >
                  {p}
                </button>
              ))}
            </div>
            {s.pestDraft !== "" && (
              <div style="margin-top:12px">
                <p style="margin:0">
                  Since when? This warns everybody who has a cutting from after
                  that.
                </p>
                <div style={`${ROW};margin-top:8px`}>
                  {sinces.map((x) => (
                    <button
                      type="button"
                      onClick={() =>
                        s.warn({ pest: s.pestDraft, months: x.months })}
                      style={QUIET}
                    >
                      {x.words}
                    </button>
                  ))}
                </div>
              </div>
            )}
          </div>
        )}
        <p style={`${ROW};margin-top:18px`}>
          <button
            type="button"
            onClick={() => s.mourn({ dead: s.ended === "" })}
            style={QUIET}
          >
            {s.ended === "" ? "The plant has died" : "It lives after all"}
          </button>
        </p>
      </section>
    ),
  };
});
