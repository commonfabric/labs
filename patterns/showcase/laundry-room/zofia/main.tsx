/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * One neighbor's washing, in Polish and in very large type.
 *
 * The board knows who is looking, so she says once where she lives and never who
 * she is. This pattern keeps no bookings. It reads them from a laundry board it is
 * connected to and sends every change to that board's verbs, so it needs only
 * the part of the board that `laundry.ts` declares.
 */

import {
  type Default,
  handler,
  type InstanceRef,
  pattern,
  type PatternState,
  type PerSession,
  TITLE,
  UI,
  type Wish,
} from "@commonfabric/pattern-language";

import {
  buttons,
  choice,
  choices,
  doorField,
  freed,
  hours,
  huge,
  label,
  main,
  moonShadow,
  note,
  number,
  other,
  page,
  person,
  photo,
  place,
  portrait,
  question,
  sky,
  small,
  sun,
  taken,
  today as todayLine,
  waiting,
  waitingText,
  when,
  whenText,
} from "./look.ts";
import { ownName, type ProfileView } from "../people.ts";
import type { Laundry } from "./laundry.ts";
import { date, dayName, type Part, partName, weekday } from "./words.ts";

interface State {
  laundry?: InstanceRef<Laundry>;

  /**
   * The profile that her home offers. The board looks it up itself, but in a
   * call from this view it finds one only if this view has asked for it too.
   */
  profile?: Wish<InstanceRef<ProfileView>, "home", "profile">;

  /** The number typed before the board knows her door. */
  door: PerSession<Default<number, 0>>;

  /**
   * The booking she is changing, or "none" for a first one. The questions stay
   * open while it is still her next booking, so they close when the board shows
   * the new time and stay when the board refused it.
   */
  changing: PerSession<Default<string, "">>;

  /** The day chosen for the new time. */
  day: PerSession<Default<number, 0>>;
}

const connect = handler<
  { laundry: InstanceRef<Laundry> },
  Pick<State, "laundry">
>(({ laundry }, state) => {
  state.laundry = laundry;
});

const typeDoor = handler<
  { value: string },
  Pick<State, "door">
>(({ value }, state) => {
  state.door = Number(value);
});

const change = handler<{ booking: string }, Pick<State, "changing" | "day">>(
  ({ booking }, state) => {
    state.changing = booking;
    state.day = 0;
  },
);

const chooseDay = handler<{ day: number }, Pick<State, "day">>(
  ({ day }, state) => {
    state.day = day;
  },
);

export const LaundryForZofia = pattern((
  state: PatternState<State>,
  { viewer },
) => {
  const { laundry, profile, door, changing, day: chosen } = state;
  const changeHere = change(state);
  const pickDay = chooseDay(state);
  const own = ownName(profile, viewer);

  const today = laundry === undefined ? 0 : laundry.today;
  const flat = laundry === undefined ? 0 : laundry.myFlat;
  const waits = laundry !== undefined && laundry.me.waiting;
  const wash = laundry === undefined || flat === 0
    ? undefined
    : laundry.bookings.washes.find((w) => w.flat === flat);
  const done = laundry === undefined || flat === 0
    ? undefined
    : laundry.finished.washes.find((w) => w.flat === flat);

  const booking = wash === undefined
    ? "none"
    : `${wash.day} ${wash.part} ${wash.machine}`;
  const asking = flat !== 0 && changing === booking;
  const time = wash === undefined
    ? ""
    : `${dayName(wash.day, today)} ${partName(wash.part)}`;
  const sentence = wash === undefined
    ? "Nie masz zapisanego prania"
    : `Twoje pranie: ${time}, pralka ${wash.machine}`;

  return {
    connect: connect(state),
    sentence,
    [TITLE]: sentence,
    [UI]: (
      <div style={page}>
        {laundry === undefined && (
          <p style={question}>
            Ten ekran nie jest jeszcze połączony z pralnią.
          </p>
        )}
        {laundry !== undefined && (
          <p style={todayLine}>
            {`Dzisiaj jest ${weekday(today)}, ${date(today)}`}
          </p>
        )}

        {laundry !== undefined && flat !== 0 && (
          <p style={person}>
            {(laundry.me.picture === undefined
              ? []
              : [{ file: laundry.me.picture }]).map((f) => (
                <span style={portrait}>
                  {laundry.me.name.slice(0, 1)}
                  <img src={f.file} alt="" style={photo} />
                </span>
              ))}
            <span>{`${laundry.me.name}, mieszkanie ${flat}`}</span>
          </p>
        )}

        {laundry !== undefined && waits && (
          <section aria-label="Mieszkanie">
            <h1 role="status" style={question}>
              {`Ktoś z mieszkania ${laundry.me.flat} musi to potwierdzić.`}
            </h1>
            <div style={buttons}>
              <button
                type="button"
                data-pending-group="pranie"
                data-pending-text="Chwileczkę…"
                style={other}
                onClick={laundry.moveOut}
              >
                Inne mieszkanie
              </button>
            </div>
          </section>
        )}

        {laundry !== undefined && flat === 0 && !waits && (
          <section aria-label="Mieszkanie">
            <h1 style={question}>Które mieszkanie?</h1>
            {own !== "" && <p style={note}>{`Sąsiedzi zobaczą: ${own}.`}</p>}
            <input
              type="number"
              aria-label="Numer mieszkania"
              style={doorField}
              value={door === 0 ? "" : `${door}`}
              onChange={typeDoor(state)}
            />
            <div style={buttons}>
              <button
                type="button"
                data-pending-group="pranie"
                data-pending-text="Zapisuję…"
                style={main}
                onClick={() => laundry.settle({ flat: door })}
              >
                Dobrze
              </button>
            </div>
          </section>
        )}

        {laundry !== undefined && flat !== 0 && !asking &&
          done !== undefined && (wash === undefined || wash.day !== today) && (
          <section aria-label="Pranie skończone">
            <h1 role="status" style={huge}>Gotowe</h1>
            <p style={freed}>{`Pralka ${done.machine} jest już wolna.`}</p>
            <p style={note}>
              {wash === undefined
                ? sentence
                : `Następne pranie: ${time}, ${date(wash.day)}.`}
            </p>
            <div style={buttons}>
              <button
                type="button"
                data-pending-group="pranie"
                data-pending-text="Zapisuję…"
                style={other}
                onClick={() =>
                  laundry.book({
                    day: today,
                    part: done.part,
                    machine: done.machine,
                  })}
              >
                To pomyłka
              </button>
              <button
                type="button"
                data-pending-group="pranie"
                data-pending-text="Chwileczkę…"
                style={other}
                onClick={() => changeHere({ booking })}
              >
                Zmień
              </button>
            </div>
          </section>
        )}

        {laundry !== undefined && flat !== 0 && !asking &&
          done === undefined && wash === undefined && (
          <section aria-label="Twoje pranie">
            <h1 style={question}>Nie masz zapisanego prania.</h1>
            <div style={buttons}>
              <button
                type="button"
                data-pending-group="pranie"
                data-pending-text="Chwileczkę…"
                style={main}
                onClick={() => changeHere({ booking })}
              >
                Wybierz dzień
              </button>
            </div>
          </section>
        )}

        {laundry !== undefined && wash !== undefined && !asking &&
          (done === undefined || wash.day === today) && (
          <section aria-label="Twoje pranie">
            <h1 style={label}>Twoje pranie</h1>
            <div style={when}>
              <p style={whenText}>
                <span style={huge}>{dayName(wash.day, today)}</span>
                <span style={huge}>{partName(wash.part)}</span>
              </p>
              <span style={sky}>
                <svg viewBox="0 0 80 60" width="100%" height="100%">
                  <path
                    d="M9 52a31 36 0 0 1 62 0"
                    fill="none"
                    stroke="#5c5c70"
                    stroke-width="3"
                  />
                  <path
                    d="M3 55H77"
                    stroke="#ffffff"
                    stroke-width="5"
                    stroke-linecap="round"
                  />
                </svg>
                <span style={sun(wash.part)}>
                  <span style={moonShadow(wash.part)} />
                </span>
              </span>
            </div>
            <p style={place}>
              <span>
                pralka <span style={number}>{`${wash.machine}`}</span>
              </span>
              <span style={hours}>{`od ${wash.from} do ${wash.until}`}</span>
            </p>
            <div style={buttons}>
              {wash.day === today && (
                <button
                  type="button"
                  data-pending-group="pranie"
                  data-pending-text="Zapisuję…"
                  style={main}
                  onClick={() =>
                    laundry.finish({
                      day: wash.day,
                      part: wash.part,
                      machine: wash.machine,
                    })}
                >
                  Skończyłam
                </button>
              )}
              <button
                type="button"
                data-pending-group="pranie"
                data-pending-text="Chwileczkę…"
                style={other}
                onClick={() => changeHere({ booking })}
              >
                Zmień
              </button>
            </div>
          </section>
        )}

        {laundry !== undefined && asking && chosen === 0 && (
          <section aria-label="Dzień">
            <h1 style={question}>Kiedy chcesz prać?</h1>
            <div style={choices}>
              {[0, 1, 2, 3, 4, 5, 6].map((ahead) => {
                const open = laundry.calendar.places.some((p) =>
                  p.day === today + ahead && p.flat === 0
                );
                return open
                  ? (
                    <button
                      type="button"
                      data-pending-group="pranie"
                      data-pending-text="Chwileczkę…"
                      style={choice}
                      aria-label={`${dayName(today + ahead, today)}, ${
                        date(today + ahead)
                      }`}
                      onClick={() => pickDay({ day: today + ahead })}
                    >
                      <span>{dayName(today + ahead, today)}</span>
                      <span style={small}>{date(today + ahead)}</span>
                    </button>
                  )
                  : (
                    <p style={taken}>
                      <span>{dayName(today + ahead, today)}</span>
                      <span style={small}>zajęte</span>
                    </p>
                  );
              })}
            </div>
            <div style={buttons}>
              <button
                type="button"
                data-pending-group="pranie"
                data-pending-text="Chwileczkę…"
                style={main}
                onClick={() => changeHere({ booking: "" })}
              >
                Wróć
              </button>
              {wash !== undefined && (
                <button
                  type="button"
                  data-pending-group="pranie"
                  data-pending-text="Zapisuję…"
                  style={other}
                  onClick={() =>
                    laundry.finish({
                      day: wash.day,
                      part: wash.part,
                      machine: wash.machine,
                    })}
                >
                  Nie będę prać
                </button>
              )}
            </div>
          </section>
        )}

        {laundry !== undefined && asking && chosen !== 0 && (
          <section aria-label="Pora dnia">
            <p style={label}>{`${dayName(chosen, today)}, ${date(chosen)}`}</p>
            <h1 style={question}>O jakiej porze?</h1>
            <div style={choices}>
              {(["morning", "midday", "afternoon", "evening"] as Part[]).map(
                (part) => {
                  const spot = laundry.calendar.places.find((p) =>
                    p.day === chosen && p.part === part && p.flat === 0
                  );
                  return spot === undefined
                    ? (
                      <p style={taken}>
                        <span>{partName(part)}</span>
                        <span style={small}>zajęte</span>
                      </p>
                    )
                    : wash === undefined
                    ? (
                      <button
                        type="button"
                        data-pending-group="pranie"
                        data-pending-text="Zapisuję…"
                        style={choice}
                        aria-label={partName(part)}
                        onClick={() =>
                          laundry.book({
                            day: spot.day,
                            part: spot.part,
                            machine: spot.machine,
                          })}
                      >
                        <span>{partName(part)}</span>
                        <span style={small}>
                          {`od ${spot.from} do ${spot.until}`}
                        </span>
                      </button>
                    )
                    : (
                      <button
                        type="button"
                        data-pending-group="pranie"
                        data-pending-text="Zapisuję…"
                        style={choice}
                        aria-label={partName(part)}
                        onClick={() =>
                          laundry.move({
                            from: {
                              day: wash.day,
                              part: wash.part,
                              machine: wash.machine,
                            },
                            to: {
                              day: spot.day,
                              part: spot.part,
                              machine: spot.machine,
                            },
                          })}
                      >
                        <span>{partName(part)}</span>
                        <span style={small}>
                          {`od ${spot.from} do ${spot.until}`}
                        </span>
                      </button>
                    );
                },
              )}
            </div>
            <div style={buttons}>
              <button
                type="button"
                data-pending-group="pranie"
                data-pending-text="Chwileczkę…"
                style={main}
                onClick={() => pickDay({ day: 0 })}
              >
                Wróć
              </button>
            </div>
          </section>
        )}
        <div style={waiting}>
          <span
            role="status"
            data-pending-output="pranie"
            style={waitingText}
          />
        </div>
      </div>
    ),
  };
});

export default LaundryForZofia;
