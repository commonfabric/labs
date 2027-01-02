/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * Says when to sow, plant out and harvest each crop. Everything counts from the
 * last frost, which the person sets, so it fits any climate on both halves of
 * the earth.
 *
 * Practice for level 3. Uses what 08, 09, 11, 12 and 13 show. `crops.ts` has the
 * starting crops, `garden.ts` the calculations, `actions.ts` the handlers, and
 * `styles.ts` the drawings.
 */

import {
  pattern,
  type PatternState,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";
import {
  add,
  choosePots,
  chooseSide,
  clearForm,
  finish,
  forget,
  grow,
  growsAlready,
  moveFrost,
  select,
  setHalf,
  type State,
  takeBack,
  typeName,
  typeRipe,
  typeWeeks,
} from "./actions.ts";
import {
  dateOf,
  doneName,
  FROST_WEEK,
  gardenYear,
  inWords,
  nextJob,
  planText,
  stepBefore,
  stepOf,
  taskName,
  weeksLate,
  whenText,
} from "./garden.ts";
import {
  bedStyle,
  choicesStyle,
  detailStyle,
  growthPath,
  harvestPath,
  monthStyle,
  mutedStyle,
  numberStyle,
  packetsStyle,
  packetStyle,
  packetTextStyle,
  picturePath,
  pictureStyle,
  seedPath,
  soilStyle,
  submitStyle,
} from "./styles.ts";

export default pattern((s: PatternState<State>, { utcDay }) => {
  const garden = gardenYear(s.frostMonth, s.frostDay, dateOf(utcDay));
  const growing = s.crops.filter((crop) => crop.growing);
  const resting = s.crops.filter((crop) => !crop.growing);
  const jobs = growing
    .map((crop) => ({ crop, ...nextJob(crop, garden) }))
    .toSorted((a, b) => a.from - b.from);
  const open = jobs.filter((job) => job.from <= garden.week);
  const later = jobs.filter((job) => job.from > garden.week);
  // A phone has room for the name of every second month.
  const months = [1, 3, 5, 7, 9];
  // The beds begin in the middle of a month. This is the first whole one.
  const firstMonth = new Temporal.PlainDate(
    garden.start.year,
    garden.start.month,
    1,
  ).add({ months: 1 });
  const today = garden.week * 8 + 4;
  const otherHalf = s.frostMonth <= 6 ? "south" : "north";
  const done = finish(s);
  return {
    jobs: jobs.map((job) => ({
      name: job.crop.name,
      task: taskName(job.crop, job.step),
      when: whenText(job.from, job.end, garden),
      open: job.from <= garden.week,
    })),
    crops: s.crops,
    finish: done,
    [TITLE]: "Garden year",
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#35692d", dark: "#a5d68f" } }}>
        <div style="display:grid;grid-template-columns:minmax(0, 1fr);gap:1.5rem;box-sizing:border-box;width:100%;max-width:50rem;margin:0 auto;padding:1.5rem 1rem">
          <header style="display:grid;gap:0.5rem">
            <h1 style="margin:0;font-size:1.75rem;line-height:1.2">
              {open.length === 0
                ? "The garden can wait"
                : open.length === 1
                ? "One job in the garden"
                : `${open.length} jobs in the garden`}
            </h1>
            <p style={`margin:0;${mutedStyle}`}>
              The last frost here is around{" "}
              <strong style="color:var(--cf-theme-color-text)">
                {inWords(garden.frost)}
              </strong>. If you do not know it, ask a neighbor who gardens.
            </p>
            <div style={choicesStyle}>
              <cf-button
                variant="outline"
                onClick={() =>
                  moveFrost(s)({ weeks: -1 })}
              >
                A week earlier
              </cf-button>
              <cf-button
                variant="outline"
                onClick={() => moveFrost(s)({ weeks: 1 })}
              >
                A week later
              </cf-button>
              <cf-button
                variant="ghost"
                aria-label={`My garden is ${otherHalf} of the equator`}
                onClick={() =>
                  setHalf(s)({ month: (s.frostMonth + 5) % 12 + 1 })}
              >
                My garden is {otherHalf} of the equator
              </cf-button>
            </div>
          </header>

          {open.length > 0 && (
            <section aria-label="Now" style={packetsStyle}>
              {open.map((job) => (
                <div style={packetStyle(job.crop.color)}>
                  <div style={pictureStyle(job.crop.color)}>
                    <svg viewBox="0 0 48 48" width="48" height="48">
                      <path d={picturePath(job.step)} fill="#2c2116" />
                    </svg>
                  </div>
                  <div style={packetTextStyle}>
                    <strong>{job.crop.name}</strong>
                    <span>{taskName(job.crop, job.step)}</span>
                    <span style={mutedStyle}>
                      {whenText(job.from, job.end, garden)}
                    </span>
                    <cf-button
                      aria-label={`Done: ${
                        taskName(job.crop, job.step)
                      }, ${job.crop.name}`}
                      onClick={() => done({ crop: job.crop, step: job.step })}
                    >
                      Done
                    </cf-button>
                  </div>
                </div>
              ))}
            </section>
          )}

          <section aria-label="Next" style={packetsStyle}>
            {later.slice(0, 4).map((job) => (
              <div style={packetStyle(job.crop.color)}>
                <div style={packetTextStyle}>
                  <strong>{job.crop.name}</strong>
                  <span>{taskName(job.crop, job.step)}</span>
                  <span style={mutedStyle}>
                    {whenText(job.from, job.end, garden)}
                  </span>
                </div>
              </div>
            ))}
          </section>

          <p style={`margin:0;${mutedStyle}`}>
            Press a crop to see its dates, or to say that it is growing already.
          </p>

          <section aria-label="Beds" style={soilStyle}>
            <div style="position:relative;height:1.5rem;margin-left:6.25rem;overflow:hidden;font-size:0.75rem">
              {months.map((month) => {
                const first = firstMonth.add({ months: month });
                return (
                  <span style={monthStyle(garden.start.until(first).days)}>
                    {inWords(first).slice(0, 3)}
                  </span>
                );
              })}
            </div>
            {growing.map((crop) => (
              <div>
                <button
                  type="button"
                  aria-label={`Show ${crop.name}`}
                  aria-expanded={crop === s.selected}
                  style={bedStyle}
                  onClick={() =>
                    select(s)({ crop: crop === s.selected ? undefined : crop })}
                >
                  <span style="min-width:0;padding-right:0.5rem;overflow-wrap:anywhere">
                    {crop.name}
                  </span>
                  <svg viewBox="0 0 416 28" width="100%" aria-hidden="true">
                    <line
                      x1="0"
                      x2="416"
                      y1="27.5"
                      y2="27.5"
                      stroke="#5a4532"
                    />
                    <path
                      d={growthPath(crop, weeksLate(crop, garden))}
                      fill="#5f9a4c"
                    />
                    <path
                      d={seedPath(crop, weeksLate(crop, garden))}
                      stroke="#f6ead8"
                      stroke-width={crop.plant === undefined ? 4 : 7}
                    />
                    <path
                      d={harvestPath(crop, weeksLate(crop, garden))}
                      fill={crop.color}
                    />
                    <line
                      x1={FROST_WEEK * 8}
                      x2={FROST_WEEK * 8}
                      y1="0"
                      y2="28"
                      stroke="#9fd3f2"
                      stroke-width="2"
                    />
                    <line
                      x1={today}
                      x2={today}
                      y1="0"
                      y2="28"
                      stroke="#ffffff"
                      stroke-width="2"
                    />
                  </svg>
                </button>
                {crop === s.selected && (
                  <div style={detailStyle}>
                    <span>{planText(crop, garden)}</span>
                    <div style={choicesStyle}>
                      {stepOf(crop, garden) !== undefined && (
                        <cf-button
                          variant="outline"
                          aria-label={`Take back: ${
                            doneName(crop.step ?? "sown")
                          }`}
                          onClick={() =>
                            takeBack(s)({ crop, step: stepBefore(crop) })}
                        >
                          Take back: {doneName(crop.step ?? "sown")}
                        </cf-button>
                      )}
                      {stepOf(crop, garden) === undefined &&
                        garden.week >= (crop.plant ?? crop.sow) && (
                        <cf-button
                          variant="outline"
                          onClick={() => growsAlready(s)({ crop })}
                        >
                          It is growing already
                        </cf-button>
                      )}
                      <cf-button
                        variant="ghost"
                        color="neutral"
                        onClick={() => grow(s)({ crop, growing: false })}
                      >
                        Not this year
                      </cf-button>
                    </div>
                  </div>
                )}
              </div>
            ))}
            <p style="display:flex;flex-wrap:wrap;gap:0.25rem 1rem;margin:0.75rem 0 0;font-size:0.8125rem">
              <span>Dashes: sow in the garden</span>
              <span>Thick line: in pots in the house</span>
              <span>Blue: last frost</span>
              <span>White: today</span>
            </p>
          </section>

          {resting.length > 0 && (
            <section aria-label="Not this year" style="display:grid;gap:0.5rem">
              <h2 style="margin:0;font-size:1rem">Not this year</h2>
              {resting.map((crop) => (
                <div style={choicesStyle}>
                  <span style="flex:1 1 8rem;min-width:0;overflow-wrap:anywhere">
                    {crop.name}
                  </span>
                  {
                    /* The next crop moves up, so a removal takes two steps. A
                      second quick press on "Remove for good" meets "Keep". */
                  }
                  {crop === s.selected && (
                    <cf-button
                      aria-label={`Yes, remove ${crop.name}`}
                      onClick={() => forget(s)({ crop })}
                    >
                      Yes, remove
                    </cf-button>
                  )}
                  {crop === s.selected && (
                    <cf-button
                      variant="ghost"
                      color="neutral"
                      aria-label={`Keep ${crop.name}`}
                      onClick={() => select(s)({ crop: undefined })}
                    >
                      Keep it for another year
                    </cf-button>
                  )}
                  {crop !== s.selected && (
                    <cf-button
                      variant="outline"
                      aria-label={`Grow ${crop.name} again`}
                      onClick={() => grow(s)({ crop, growing: true })}
                    >
                      Grow it again
                    </cf-button>
                  )}
                  {crop !== s.selected && (
                    <cf-button
                      variant="ghost"
                      color="neutral"
                      aria-label={`Remove ${crop.name} for good`}
                      onClick={() => select(s)({ crop })}
                    >
                      Remove for good
                    </cf-button>
                  )}
                </div>
              ))}
            </section>
          )}

          <form
            role="form"
            aria-label="Add a crop"
            onSubmit={clearForm(s)}
            style={`${choicesStyle};row-gap:0.75rem`}
          >
            <h2 style="flex:1 0 100%;margin:0;font-size:1rem">
              From another seed packet
            </h2>
            <input
              aria-label="Crop"
              placeholder="Such as basil"
              value={s.name}
              onInput={typeName(s)}
            />
            <span style={choicesStyle}>
              Sow
              <input
                aria-label="Weeks from the last frost"
                type="number"
                style={numberStyle}
                value={s.weeks}
                onInput={typeWeeks(s)}
              />
              weeks
              {["before", "after"].map((side) => (
                <cf-button
                  size="sm"
                  variant={s.side === side ? "solid" : "outline"}
                  aria-label={side}
                  aria-pressed={s.side === side}
                  onClick={() => chooseSide(s)({ side })}
                >
                  {side}
                </cf-button>
              ))}
              the last frost
            </span>
            <span style={choicesStyle}>
              Ripe after
              <input
                aria-label="Weeks until it is ripe"
                type="number"
                style={numberStyle}
                value={s.ripe}
                onInput={typeRipe(s)}
              />
              weeks
            </span>
            <cf-checkbox
              role="checkbox"
              checked={s.pots}
              onClick={() => choosePots(s)({ checked: !s.pots })}
            >
              Start it in pots indoors
            </cf-checkbox>
            {/* A press, or Enter in a field, also submits the form. */}
            <button
              type="submit"
              style={submitStyle}
              onClick={add(s)}
            >
              Add it to the beds
            </button>
          </form>
        </div>
      </cf-theme>
    ),
  };
});
