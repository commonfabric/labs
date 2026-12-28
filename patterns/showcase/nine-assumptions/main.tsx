/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * A forecast for a bakery's second shop, made of nine assumptions. Whoever can
 * see whether an assumption is true corrects it, and the chart changes for
 * everybody. The wages are the ninth. Only the owners can read them, and so
 * only they can read the profit.
 */

import {
  isUnavailable,
  pattern,
  type PatternState,
  principalOf,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

import { closed, current, long, marked, reading, up } from "./chart.ts";
import {
  comeIn,
  compare,
  count,
  example,
  look,
  openShop,
  paste,
  setLines,
  setPay,
  setPayDraft,
  settle,
  slide,
  stopTrying,
  take,
  tryOut,
} from "./handlers.ts";
import { LeftOver, Shutter } from "./shutter.tsx";
import type { State } from "./schemas.ts";
import { Headline } from "./headline.tsx";
import {
  AMOUNT,
  AMOUNT_NAME,
  AMOUNT_VALUE,
  BUTTON,
  FIELD,
  HEADING,
  LOAF_SHAPE,
  PAGE,
  RED_BUTTON,
  SIGN_LETTERS,
  SMALL,
  STRONG_BUTTON,
} from "./styles.ts";
import { COSTS, expected, GROWTH, reach, slope, sumOf } from "./sum.ts";
import { euros, shareWords } from "./words.ts";

export default pattern((s: PatternState<State>, { viewer, utcDay }) => {
  const isOwner = s.owners.includes(viewer);
  const card = s.profile === undefined || isUnavailable(s.profile.profile)
    ? undefined
    : s.profile.profile;
  const myName = card !== undefined &&
      principalOf(card.principal, "represents-principal") === viewer
    ? card.displayName
    : "";
  const signedIn = s.people.some((one) => one.principal === viewer);

  // The forecast that everybody uses, and the one that this tab tries out.
  const used = s.assumptions.map((a) => ({
    slot: a.slot,
    value: a.value,
    spread: a.spread,
  }));
  const sum = sumOf(used);
  const settled = sum.outlook;
  const old = s.against ?? s.forecasts.at(0);
  const behind = old === undefined ? settled : {
    start: old.start,
    growth: old.growth,
    near: old.near,
    drift: old.drift,
  };

  // Each week as the forecasts see it, in euros.
  const lines = s.weeks.map((week) => {
    const n = week.number;
    const middle = expected(settled, n);
    const half = middle * reach(settled, n);
    const oldMiddle = expected(behind, n);
    const oldHalf = oldMiddle * reach(behind, n);
    return {
      number: n,
      dates: week.dates,
      note: week.note,
      total: week.total,
      days: week.days,
      middle,
      low: middle - half,
      high: middle + half,
      oldLow: oldMiddle - oldHalf,
      oldHigh: oldMiddle + oldHalf,
    };
  });
  const full = lines.filter((w) => w.days >= 7);
  const lastFull = full.reduce((last, w) => Math.max(last, w.number), 0);
  const lastWeek = lines.filter((w) => w.days > 0).reduce(
    (last, w) => Math.max(last, w.number),
    1,
  );
  // The last week that the forecast got right, and how much is missing since.
  const fits = full.filter((w) => w.total >= w.low).reduce(
    (last, w) => Math.max(last, w.number),
    0,
  );
  const below = lastFull - fits;
  const gap = full.filter((w) => w.number > fits).reduce(
    (sum, w) => sum + w.middle - w.total,
    0,
  );

  // The assumptions that somebody counted, while the forecast still uses the
  // old value, and how much of the difference each would explain.
  const reds = s.assumptions.filter((a) => a.counted !== undefined).map((a) => {
    const more = (a.counted ?? a.value) - a.value;
    const corrected = {
      start: settled.start + slope(sum, a.slot) * more,
      growth: settled.growth + (a.slot === GROWTH ? more / 100 : 0),
      near: 0,
      drift: 0,
    };
    const explained = full.filter((w) => w.number > fits).reduce(
      (all, w) => all + w.middle - expected(corrected, w.number),
      0,
    );
    return {
      slot: a.slot,
      by: a.holderName,
      counted: a.countedText,
      text: a.text,
      share: shareWords(explained / Math.max(1, gap)),
    };
  });

  const lowest = lines.reduce(
    (low, w) => Math.min(low, w.low, w.oldLow),
    full.reduce((low, w) => Math.min(low, w.total), 1000000),
  );
  const highest = lines.reduce(
    (high, w) => Math.max(high, w.high, w.oldHigh),
    0,
  );
  const floor = Math.floor(lowest / 1000) * 1000;
  const span = Math.max(2000, Math.ceil(highest / 1000) * 1000 - floor);
  const axis = { floor, span };
  // The same weeks as places on the chart, in percent.
  const weeks = lines.map((w) => ({
    number: w.number,
    dates: w.dates,
    total: w.total,
    days: w.days,
    note: w.note,
    text: reading(w.number, w.dates, w.total, w.days, w.low, w.high),
    dot: up(axis, w.total),
    low: up(axis, w.low),
    long: long(axis, w.high - w.low),
    oldLow: up(axis, w.oldLow),
    oldLong: long(axis, w.oldHigh - w.oldLow),
  }));
  // Goes up with every change, by whoever makes it.
  const version = s.forecasts.length +
    s.assumptions.reduce((sum, a) => sum + a.noted, 0);
  const places = weeks.map((w) =>
    `--b${w.number}v${version}:${w.low}%;--h${w.number}v${version}:${w.long}%;`
  ).join("");
  // The page while this tab tries nothing.
  const calm =
    `${places}--nv${version}:0%;--calmv${version}:block;--tryv${version}:none;--seenv${version}:0;--oldv${version}:${
      s.forecasts.length > 1 ? 1 : 0
    };${closed(version)}`;
  const at = s.week > 0 ? s.week : lastWeek;
  const chosen = lines.find((w) => w.number === at);
  const spot = {
    week: at,
    dates: chosen?.dates ?? "",
    total: chosen?.total ?? 0,
    days: chosen?.days ?? 0,
  };
  const income = spot.days >= 7 ? spot.total : (chosen?.middle ?? 0);
  const costs = used.find((one) => one.slot === COSTS)?.value ?? 0;
  const owners = s.people.filter((one) =>
    s.owners.includes(one.principal)
  ).map((one) => one.name).join(" and ") || "the owners";

  return {
    opened: s.opened,
    assumptions: s.assumptions,
    weeks: s.weeks,
    forecasts: s.forecasts,
    wages: s.pay,
    openShop: openShop(s),
    comeIn: comeIn(s),
    take: take(s),
    count: count(s),
    settle: settle(s),
    setPay: setPay(s),
    paste: paste(s),
    [TITLE]: "The shop at the station",
    [UI]: (
      <div style={PAGE}>
        <div style="background-color:#0f4a39;color:#ffffff">
          <div style="box-sizing:border-box;max-width:1220px;margin:0 auto;padding:20px 24px 26px">
            <div style="display:flex;flex-wrap:wrap;gap:8px 24px;align-items:center;justify-content:space-between">
              <div
                style={`${SIGN_LETTERS};padding:5px 16px;border:3px solid #ffffff;border-radius:8px;font-size:20px;line-height:26px`}
              >
                {owners === "the owners" ? "The bakery" : owners}, at the
                station
              </div>
              {myName !== "" && !signedIn && (
                <button type="button" onClick={comeIn(s)} style={BUTTON}>
                  Sign in as {myName}
                </button>
              )}
              {myName === "" && (
                <span style="font-size:16px">
                  Make a profile on your home page to change anything here.
                </span>
              )}
            </div>
            <Headline weeks={lastFull} below={below} />
            <div style="max-width:720px;font-size:20px;line-height:28px">
              {below > 0 && reds.map((red) => (
                <p style="margin:0">
                  {red.by} counted {red.counted} where the forecast says{" "}
                  {red.text}. That explains {red.share}.
                </p>
              ))}
              {(below === 0 || reds.length === 0) &&
                s.forecasts.slice(-1).map((last) => (
                  <p style="margin:0">
                    {last.by}, {last.day}: {last.change}.
                  </p>
                ))}
            </div>
          </div>
        </div>

        {s.assumptions.length === 0 && isOwner && (
          <div style="max-width:1220px;margin:0 auto;padding:32px 24px">
            <p style="margin:0 0 14px">
              Look around with an invented shop first. It opened six weeks ago.
            </p>
            <button
              type="button"
              onClick={() =>
                openShop(s)({ day: utcDay - (utcDay + 3) % 7 - 42 })}
              style={STRONG_BUTTON}
            >
              Open the invented shop
            </button>
          </div>
        )}

        {s.assumptions.length > 0 && (
          <div
            style={`${calm}${marked(lastWeek)}`}
          >
            <div style={s.mark}>
              <div style={s.look}>
                <div style={current(version)}>
                  <div style="box-sizing:border-box;display:flex;flex-wrap:wrap;gap:4px 18px;max-width:1220px;margin:0 auto;padding:16px 24px 0;font-size:15px;line-height:22px;color:#47554e">
                    <span>
                      <span style="display:inline-block;width:12px;height:20px;margin:0 6px 0 0;border:1px solid #8a5216;border-radius:6px;background-color:#d6922f;vertical-align:middle" />
                      Expected. A longer loaf is less certain.
                    </span>
                    <span>
                      <span style="display:inline-block;width:12px;height:12px;margin:0 6px 0 0;border-radius:6px;background-color:#17211d;vertical-align:middle" />
                      The till
                    </span>
                    {s.forecasts.length > 1 && (
                      <span style="--calm:inherit;display:var(--calm)">
                        <span style="display:inline-block;width:14px;height:20px;margin:0 6px 0 0;border-radius:7px;background-color:#c3cec6;vertical-align:middle" />
                        Before: {old?.by ?? ""}, {old?.day ?? ""}
                      </span>
                    )}
                    <span style="--try:inherit;display:var(--try)">
                      <span style="display:inline-block;width:14px;height:20px;margin:0 6px 0 0;border-radius:7px;background-color:#c3cec6;vertical-align:middle" />
                      The forecast in use
                    </span>
                    {isOwner && s.pay.map((p) => (
                      <span>
                        <span style="display:inline-block;width:22px;margin:0 6px 0 0;border-top:2px dashed #0f4a39;vertical-align:middle" />
                        What the shop needs,{" "}
                        {euros(costs + p.value)}. Only the owners see this line.
                      </span>
                    ))}
                  </div>
                  <div style="box-sizing:border-box;display:flex;flex-wrap:wrap;align-items:flex-start;gap:0 28px;max-width:1220px;margin:0 auto;padding:0 24px 72px">
                    <section style="position:sticky;top:54px;z-index:3;box-sizing:border-box;flex:1 1 560px;min-width:0;padding:12px 0;background-color:#eef2ee">
                      <div style="margin:0 0 8px;font-size:17px;line-height:24px;font-weight:600">
                        <div style="--calm:inherit;display:var(--calm)">
                          Expected and real sales, week by week
                        </div>
                        <div
                          role="status"
                          style="--try:inherit;display:var(--try)"
                        >
                          {s.status}
                        </div>
                      </div>
                      <div style="position:relative;overflow:hidden;height:calc(14vw + 165px);max-height:380px;background-color:#ffffff;border-radius:8px">
                        {[0, 1, 2, 3, 4, 5, 6].map((k) =>
                          k * 2000 > span ? null : (
                            <div
                              style={`position:absolute;left:0;right:0;bottom:${
                                up(axis, floor + k * 2000)
                              }%;border-top:1px solid #dbe2dc`}
                            >
                              <span style="position:absolute;left:8px;top:2px;font-size:13px;line-height:16px;color:#5b6a62;font-variant-numeric:tabular-nums">
                                {euros(floor + k * 2000)}
                              </span>
                            </div>
                          )
                        )}
                        <div style="position:absolute;top:0;bottom:0;left:52px;right:6px;display:flex">
                          {weeks.map((week) => {
                            const w = week.number;
                            const text = week.text;
                            const dot = week.dot;
                            return (
                              <button
                                type="button"
                                aria-pressed={w === at}
                                aria-label={text}
                                title={text}
                                onClick={() =>
                                  look(s)({
                                    spot: {
                                      week: w,
                                      dates: week.dates,
                                      total: week.total,
                                      days: week.days,
                                    },
                                  })}
                                style={`--m${w}:inherit;position:relative;flex:1 1 0;min-width:0;padding:0;border:0;background-color:var(--m${w});cursor:pointer`}
                              >
                                <span
                                  style={`--old:inherit;opacity:var(--old);position:absolute;left:14%;right:14%;border-radius:14px;background-color:#d3dcd5;bottom:${week.oldLow}%;height:${week.oldLong}%`}
                                />
                                <span
                                  style={`--seen:inherit;opacity:var(--seen);position:absolute;left:14%;right:14%;border-radius:14px;background-color:#d3dcd5;bottom:${week.low}%;height:${week.long}%`}
                                />
                                <span
                                  style={`--b${w}:inherit;--h${w}:inherit;bottom:var(--b${w});height:var(--h${w});${LOAF_SHAPE}`}
                                >
                                  <span style="position:absolute;left:18%;right:18%;top:22%;height:3px;border-radius:3px;background-color:#f6d9a4" />
                                  <span style="position:absolute;left:18%;right:18%;top:48%;height:3px;border-radius:3px;background-color:#f6d9a4" />
                                  <span style="position:absolute;left:18%;right:18%;top:74%;height:3px;border-radius:3px;background-color:#f6d9a4" />
                                </span>
                                {week.days >= 7 && (
                                  <span
                                    style={`--b${w}:inherit;position:absolute;left:calc(50% - 1px);width:2px;background-color:#c2331d;bottom:${dot}%;height:calc(var(--b${w}) - ${dot}%)`}
                                  />
                                )}
                                {week.days >= 7 && (
                                  <span
                                    style={`position:absolute;box-sizing:border-box;left:calc(50% - 8px);width:16px;height:16px;margin-bottom:-8px;border:2px solid #ffffff;border-radius:8px;background-color:#17211d;bottom:${dot}%`}
                                  />
                                )}
                                {week.days >= 7 && (
                                  <span
                                    style={`--b${w}:inherit;position:absolute;overflow:hidden;left:calc(50% - 8px);width:16px;max-height:16px;margin-bottom:-8px;bottom:${dot}%;height:calc((var(--b${w}) - ${dot}%) * 100)`}
                                  >
                                    <span style="position:absolute;box-sizing:border-box;left:0;bottom:0;width:16px;height:16px;border:2px solid #ffffff;border-radius:8px;background-color:#c2331d" />
                                  </span>
                                )}
                              </button>
                            );
                          })}
                        </div>
                        {isOwner && s.pay.map((p) => (
                          <div
                            style={`--n:inherit;position:absolute;left:0;right:0;border-top:2px dashed #0f4a39;bottom:calc(${
                              up(axis, costs + p.value)
                            }% + var(--n))`}
                          />
                        ))}
                      </div>
                      <div style="display:flex;margin:4px 6px 0 52px">
                        {weeks.map((week) => (
                          <span style="flex:1 1 0;text-align:center;font-size:14px;line-height:18px;color:#47554e">
                            {week.number}
                          </span>
                        ))}
                      </div>
                      <div style="min-height:48px;margin:8px 0 0;font-size:17px;line-height:24px">
                        <div style="--calm:inherit;display:var(--calm)">
                          {weeks.map((week) => (
                            <div
                              style={`--r${week.number}:inherit;display:var(--r${week.number})`}
                            >
                              {week.text} {week.note}
                            </div>
                          ))}
                        </div>
                        <div style="--try:inherit;display:var(--try)">
                          {s.tryReading}
                        </div>
                      </div>
                    </section>

                    <section style="flex:1 1 400px;min-width:0;padding:16px 0 0">
                      <h2 style={HEADING}>Nine assumptions</h2>
                      <p style="margin:0 0 14px">
                        Move any of them to see what it does. Only the person
                        who can see it changes it for everybody.
                      </p>
                      {s.assumptions.map((a) => {
                        const red = a.counted !== undefined;
                        const mine = a.holder === viewer;
                        const slot = a.slot;
                        const share = reds.find((one) =>
                          one.slot === slot
                        )?.share ??
                          "";
                        return (
                          <div
                            style={`margin:0 0 12px;padding:14px 18px 16px;border-radius:8px;border:2px ${
                              a.checked !== "" || red ? "solid" : "dashed"
                            } ${red ? "#a32515" : "#9fb0a5"};background-color:${
                              red ? "#a32515" : "#ffffff"
                            };color:${red ? "#ffffff" : "#17211d"}`}
                          >
                            <div style="display:flex;gap:16px;justify-content:space-between;align-items:baseline">
                              <h3 style="margin:0;font-size:18px;line-height:24px;font-weight:600">
                                {a.title}
                              </h3>
                              <span
                                style={`${SIGN_LETTERS};flex:0 0 auto;font-size:30px;line-height:34px;text-align:right`}
                              >
                                {a.text}
                              </span>
                            </div>
                            <div style="display:flex;flex-wrap:wrap;gap:8px 12px;align-items:center;justify-content:space-between;margin:4px 0 0">
                              <p style="flex:1 1 200px;margin:0;font-size:16px;line-height:22px">
                                {red
                                  ? `${a.holderName} counted ${a.countedText} on ${a.countedOn}. That explains ${share}.`
                                  : a.checked !== ""
                                  ? `${a.holderName} checked this on ${a.checked}.`
                                  : a.holder !== undefined
                                  ? `${a.place} ${a.holderName} looks after it.`
                                  : `${a.place} Nobody has checked it.`}
                              </p>
                              <div
                                style={`--c${slot}:inherit;display:var(--c${slot});flex-wrap:wrap;gap:8px`}
                              >
                                {red && mine && (
                                  <button
                                    type="button"
                                    data-pending-group="settle"
                                    data-pending-text="Changing the forecast …"
                                    onClick={() =>
                                      settle(s)({
                                        assumption: a,
                                        value: a.counted ?? a.value,
                                      })}
                                    style={RED_BUTTON}
                                  >
                                    Use {a.countedText}
                                  </button>
                                )}
                                {a.holder === undefined && signedIn && (
                                  <button
                                    type="button"
                                    data-pending-group="settle"
                                    data-pending-text="Writing your name …"
                                    onClick={() =>
                                      take(s)({ assumption: a })}
                                    style={BUTTON}
                                  >
                                    I can see this
                                  </button>
                                )}
                                <button
                                  type="button"
                                  aria-label={`What if? ${a.title}`}
                                  onClick={() =>
                                    tryOut(s)({
                                      slot,
                                      position: `${a.value}`,
                                      bench: {
                                        cents: a.cents,
                                        before: a.before,
                                        after: a.after,
                                        value: a.value,
                                        text: a.text,
                                        slope: slope(sum, slot),
                                        tilt: slot === GROWTH ? 0.01 : 0,
                                        lift: slot === COSTS ? 88 / span : 0,
                                        start: settled.start,
                                        growth: settled.growth,
                                        near: settled.near,
                                        drift: settled.drift,
                                        floor,
                                        span,
                                        version,
                                      },
                                      spot,
                                    })}
                                  style={BUTTON}
                                >
                                  What if?
                                </button>
                              </div>
                            </div>
                            <div
                              style={`--o${slot}:inherit;display:var(--o${slot});margin:10px 0 0;padding:6px 14px 14px;border-radius:6px;background-color:${
                                red ? "#ffffff" : "#eef2ee"
                              };color:#17211d`}
                            >
                              <div style="display:flex;gap:14px;align-items:center;margin:8px 0">
                                {
                                  /* Each value of the slider is an event for the server.
                                    Two a second are few enough for it. */
                                }
                                <cf-input
                                  type="range"
                                  aria-label={a.title}
                                  min={`${a.low}`}
                                  max={`${a.high}`}
                                  step={`${a.unit}`}
                                  value={s.position}
                                  timingStrategy="throttle"
                                  timingDelay={500}
                                  oncf-change={slide(s)}
                                  style="--cf-theme-color-success:#9fb0a5;--cf-theme-color-border:#9fb0a5;flex:1 1 auto;min-width:0"
                                />
                                <strong style="flex:0 0 auto;min-width:84px;font-size:20px;text-align:right">
                                  {s.tryText}
                                </strong>
                              </div>
                              <div style="display:flex;flex-wrap:wrap;gap:8px">
                                {mine && (
                                  <button
                                    type="button"
                                    data-pending-group="settle"
                                    data-pending-text="Changing the forecast …"
                                    onClick={() =>
                                      settle(s)({
                                        assumption: a,
                                        value: s.tryValue,
                                      })}
                                    style={STRONG_BUTTON}
                                  >
                                    Use {s.tryText} for everybody
                                  </button>
                                )}
                                {mine && (
                                  <button
                                    type="button"
                                    data-pending-group="settle"
                                    data-pending-text="Writing it down …"
                                    onClick={() =>
                                      count(s)({
                                        assumption: a,
                                        value: s.tryValue,
                                      })}
                                    style={BUTTON}
                                  >
                                    Only note it
                                  </button>
                                )}
                                <button
                                  type="button"
                                  onClick={stopTrying(s)}
                                  style={BUTTON}
                                >
                                  Put it back
                                </button>
                              </div>
                            </div>
                          </div>
                        );
                      })}
                      <span data-pending-output="settle" style={SMALL} />
                      <div style="padding:14px 18px 16px;border-radius:8px;border:2px solid #9fb0a5;background-color:#ffffff">
                        <div style="display:flex;gap:16px;justify-content:space-between;align-items:baseline">
                          <h3 style="margin:0;font-size:18px;line-height:24px;font-weight:600">
                            Wages for a week
                          </h3>
                          {isOwner && s.pay.map((p) => (
                            <span
                              style={`${SIGN_LETTERS};flex:0 0 auto;font-size:30px;line-height:34px`}
                            >
                              {euros(p.value)}
                            </span>
                          ))}
                          {!isOwner && (
                            <span style="font-size:16px;font-weight:600">
                              Closed
                            </span>
                          )}
                        </div>
                        <p style="margin:2px 0 0;font-size:16px;line-height:22px">
                          Only {owners}{" "}
                          can read this one, and what is left over.
                        </p>
                        {isOwner && (
                          <div style="display:flex;flex-wrap:wrap;gap:8px;margin:10px 0 0">
                            <input
                              aria-label="Wages for a week, in euros"
                              placeholder="in euros"
                              value={s.payDraft}
                              onChange={setPayDraft(s)}
                              style={`${FIELD};max-width:160px`}
                            />
                            <button
                              type="button"
                              data-pending-group="pay"
                              data-pending-text="Writing it down …"
                              onClick={() =>
                                setPay(s)({ value: Number(s.payDraft) })}
                              style={BUTTON}
                            >
                              Write it down
                            </button>
                            <span data-pending-output="pay" style={SMALL} />
                          </div>
                        )}
                      </div>
                    </section>
                  </div>
                </div>
              </div>
            </div>
          </div>
        )}

        {s.assumptions.length > 0 && (
          <div style="background-color:#ffffff">
            <div style="box-sizing:border-box;max-width:1220px;margin:0 auto;padding:36px 24px 40px">
              <h2 style={HEADING}>What is left over in week {at}</h2>
              <div style="display:flex;flex-wrap:wrap;gap:12px;margin:14px 0 18px">
                <div style={AMOUNT}>
                  <div style={AMOUNT_NAME}>
                    {spot.days >= 7 ? "The till" : "Expected sales"}
                  </div>
                  <div style={AMOUNT_VALUE}>{euros(income)}</div>
                </div>
                <div style={AMOUNT}>
                  <div style={AMOUNT_NAME}>
                    minus flour, coffee, rent and power
                  </div>
                  <div style={AMOUNT_VALUE}>− {euros(costs)}</div>
                </div>
                {isOwner && s.pay.map((p) => (
                  <div style={AMOUNT}>
                    <div style={AMOUNT_NAME}>minus wages</div>
                    <div style={AMOUNT_VALUE}>− {euros(p.value)}</div>
                  </div>
                ))}
                {!isOwner && <Shutter name="minus wages" />}
                {isOwner && s.pay.map((p) => (
                  <div style={AMOUNT}>
                    <div style={AMOUNT_NAME}>is left over</div>
                    <div style={AMOUNT_VALUE}>
                      = {euros(income - costs - p.value)}
                    </div>
                  </div>
                ))}
                {!isOwner && <LeftOver name="is left over" />}
              </div>
              {!isOwner && (
                <p style="margin:0;max-width:720px">
                  The wages are only for{" "}
                  {owners}. Whoever knows what is left over can work out the
                  wages from the other two numbers, so that is only for them
                  too. Your page did not receive either of them.
                </p>
              )}
              {isOwner && (
                <p style="margin:0;max-width:720px">
                  The last two numbers are only for{" "}
                  {owners}. Everybody else sees the sales, the costs and two
                  closed shutters.
                </p>
              )}
            </div>
          </div>
        )}

        {s.assumptions.length > 0 && (
          <div style="box-sizing:border-box;display:flex;flex-wrap:wrap;gap:36px 48px;max-width:1220px;margin:0 auto;padding:36px 24px 0">
            <section style="flex:1 1 440px;min-width:0">
              <h2 style={HEADING}>How the forecast changed</h2>
              <p style="margin:0 0 12px">
                The chart shows one of these in gray behind the forecast in use.
              </p>
              {s.forecasts.toReversed().map((f) => (
                <button
                  type="button"
                  aria-pressed={f === old}
                  onClick={() => compare(s)({ forecast: f })}
                  style={`display:block;box-sizing:border-box;width:100%;margin:0 0 8px;padding:10px 16px;border:2px solid ${
                    f === old ? "#17211d" : "#9fb0a5"
                  };border-radius:8px;background-color:#ffffff;color:#17211d;font-family:inherit;font-size:16px;line-height:22px;text-align:left;cursor:pointer`}
                >
                  <strong>{f.by}</strong>, {f.day}
                  <br />
                  {f.change}
                </button>
              ))}
            </section>
            <section style="flex:1 1 440px;min-width:0">
              <h2 style={HEADING}>What the till says</h2>
              <p style="margin:0 0 12px">
                Paste the till’s export here, one day on a line. A week that is
                there already is replaced.
              </p>
              <textarea
                aria-label="The till’s export"
                rows={5}
                placeholder="date;receipts;amount"
                value={s.lines}
                onChange={setLines(s)}
                style={FIELD}
              />
              <div style="display:flex;flex-wrap:wrap;gap:8px 12px;align-items:center;margin:10px 0 0">
                <button
                  type="button"
                  data-pending-group="till"
                  data-pending-text="Reading the days …"
                  onClick={() => paste(s)({ text: s.lines })}
                  style={STRONG_BUTTON}
                >
                  Read it in
                </button>
                <button
                  type="button"
                  onClick={example(s)}
                  style={BUTTON}
                >
                  Show me an example
                </button>
                <span data-pending-output="till" style={SMALL} />
              </div>
            </section>
          </div>
        )}
      </div>
    ),
  };
});
