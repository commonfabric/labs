/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * The laundry board of a building with 18 flats and two washing machines.
 *
 * Neighbors book a machine for part of a day and free it when they have
 * finished. They are signed-in people with the name and picture of their own
 * profiles. A new board also shows example neighbors, who belong to nobody. The
 * outputs are plain values, so another pattern can take this instance as an
 * input and show the same bookings to one person in their own way.
 */

import {
  myRole,
  pattern,
  type PatternState,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

import { date, nextDay, type Part, weekday } from "./bookings.ts";
import {
  addDryer,
  book,
  finish,
  load,
  move,
  pickUp,
  putBack,
  repeat,
  type State,
  take,
} from "./desk.ts";
import { Dryer } from "./dryer.tsx";
import {
  action,
  actions,
  bell,
  bellGrid,
  bells,
  bellsNote,
  bellsTitle,
  cards,
  change,
  cloth,
  clothesline,
  dayColumn,
  dayDate,
  dayName,
  doneBy,
  exampleBox,
  exampleText,
  flatName,
  flatNumber,
  free,
  header,
  heldCard,
  lanes,
  leftPeg,
  machine,
  machineName,
  machineState,
  machineText,
  neighbor,
  neighbors,
  notice,
  noticeText,
  ownCard,
  ownCards,
  ownDetail,
  ownerLine,
  ownLabel,
  ownPlate,
  ownText,
  ownWhen,
  page,
  partName,
  photo,
  plate,
  portrait,
  queue,
  quiet,
  rightPeg,
  subtitle,
  target,
  title,
  todayColumn,
  todayName,
  waiting,
  waitingText,
  week,
  who,
} from "./look.ts";
import {
  admit,
  clearExamples,
  evict,
  moveOut,
  settle,
  turnAway,
} from "./flats.ts";
import {
  exampleIn,
  face,
  household,
  ownName,
  peopleIn,
  shownName,
} from "./people.ts";
import { Washer } from "./washer.tsx";

/** Formats a place as "Thursday evening". */
function when(day: number, part: Part, today: number): string {
  return `${
    day === today ? "Today" : day === today + 1 ? "Tomorrow" : weekday(day)
  }, ${part}`;
}

export default pattern((
  state: PatternState<State>,
  { utcDay: today, viewer },
) => {
  const {
    flats,
    machines,
    days,
    hours,
    residents,
    bookings,
    finished,
    held,
    profile,
  } = state;

  const me = residents.find((r) => r.principal === viewer);
  const myFlat = me === undefined || me.waiting === true ? 0 : me.flat;

  const washes = bookings
    .filter((b) => b.weekly || b.day >= today)
    .map((b) => ({
      flat: b.flat,
      name: household(b.flat, flats, residents),
      machine: b.machine,
      day: nextDay(b, today),
      ahead: nextDay(b, today) - today,
      part: b.part,
      from: hours.find((h) => h.part === b.part)?.from ?? 0,
      until: hours.find((h) => h.part === b.part)?.until ?? 0,
      weekly: b.weekly,
    }))
    .toSorted((a, b) => a.day * 24 + a.from - b.day * 24 - b.from);

  const doneToday = finished.filter((f) => f.day === today).map((f) => ({
    flat: f.flat,
    name: household(f.flat, flats, residents),
    part: f.part,
    machine: f.machine,
  }));

  const places = days.flatMap(({ ahead }) =>
    hours.flatMap(({ part, from, until }) =>
      machines.filter((m) => m.dryer !== true).map((machine) => {
        const wash = washes.find((w) =>
          w.day === today + ahead && w.part === part &&
          w.machine === machine.number
        );
        return {
          day: today + ahead,
          part,
          from,
          until,
          machine: machine.number,
          flat: wash === undefined ? 0 : wash.flat,
          name: wash === undefined ? "" : wash.name,
        };
      })
    )
  );

  // The lists below read `bookings` and not `washes`. A value made up here is
  // made again for every row of a list that uses it, and `washes` is large.

  // The held booking may have been finished in another view.
  const lifted = held !== undefined && myFlat !== 0 &&
    bookings.some((b) =>
      b.flat === myFlat && nextDay(b, today) === held.day &&
      b.part === held.part && b.machine === held.machine
    );
  const own = ownName(profile, viewer);
  const shown = me === undefined ? "" : shownName(me);

  // The page is refused when `src` gets an optional file, even after a check, so
  // each picture comes from a list of none or one. The server does not deliver
  // files from another space yet. Until it does, the initial below stays visible.
  const myFace = me === undefined ? undefined : face(me);
  const owner = myRole() === "owner";
  const settleHere = settle(state);
  const admitHere = admit(state);
  const moveOutHere = moveOut(state);
  const turnAwayHere = turnAway(state);
  const evictHere = evict(state);
  const finishHere = finish(state);
  const repeatHere = repeat(state);
  const loadHere = load(state);
  const pick = pickUp(state);
  const takeHere = take(state);

  return {
    // Another pattern can read any of these outputs and leave out the rest, but
    // it has to match every field of a record that it reads. Each record
    // therefore stays small, and a new kind of fact gets an output of its own.
    today,
    myFlat,
    me: {
      flat: me === undefined ? 0 : me.flat,
      waiting: me !== undefined && me.waiting === true,
      name: shown,
      picture: myFace,
    },
    bookings: { washes },
    calendar: { places },
    finished: { washes: doneToday },
    room: {
      flats: flats.map((f) => ({
        number: f.number,
        name: household(f.number, flats, residents),
      })),
      machines: machines.map((m) => ({
        number: m.number,
        name: m.name,
        load: m.load,
      })),
    },
    settle: settleHere,
    admit: admitHere,
    moveOut: moveOutHere,
    turnAway: turnAwayHere,
    evict: evictHere,
    clearExamples: clearExamples(state),
    book: book(state),
    finish: finishHere,
    move: move(state),
    repeat: repeatHere,
    load: loadHere,
    addDryer: addDryer(state),
    [TITLE]: "Laundry room",
    [UI]: (
      <div style={page}>
        <header style={header}>
          <div>
            <h1 style={title}>Laundry room</h1>
            <p style={subtitle}>14 Linden Street, 18 flats</p>
          </div>
          {me !== undefined && me.waiting !== true && (
            <div style={who}>
              {(myFace === undefined ? [] : [{ file: myFace }]).map((f) => (
                <span style={portrait}>
                  {shown.slice(0, 1)}
                  <img src={f.file} alt="" style={photo} />
                </span>
              ))}
              <span style={ownPlate}>{me.flat}</span>
              <span>{shown}</span>
              <button
                type="button"
                data-pending-group="board"
                data-pending-text="Moving out…"
                style={change}
                onClick={moveOutHere}
              >
                Move out
              </button>
            </div>
          )}
        </header>

        {me !== undefined && own !== "" && own !== shown && (
          <section aria-label="Your profile" style={notice}>
            <p style={noticeText}>Your neighbors see you as {shown}.</p>
            <button
              type="button"
              data-pending-group="board"
              data-pending-text="Saving…"
              style={action}
              onClick={() =>
                settleHere({ flat: me.flat })}
            >
              Show me as {own}
            </button>
          </section>
        )}

        {me !== undefined && me.waiting === true && (
          <section aria-label="Your flat" style={notice}>
            <p role="status" style={noticeText}>
              Somebody in flat {me.flat} has to let you in.
            </p>
            <button
              type="button"
              data-pending-group="board"
              data-pending-text="One moment…"
              style={quiet}
              onClick={moveOutHere}
            >
              Choose another flat
            </button>
          </section>
        )}

        {residents.filter((r) =>
          r.waiting === true && myFlat !== 0 && r.flat === myFlat
        ).map((person) => {
          const picture = face(person);
          return (
            <section aria-label="At your door" style={notice}>
              {(picture === undefined ? [] : [{ file: picture }]).map((f) => (
                <span style={portrait}>
                  {shownName(person).slice(0, 1)}
                  <img src={f.file} alt="" style={photo} />
                </span>
              ))}
              <p style={noticeText}>
                {person.profile === undefined
                  ? "Somebody without a profile"
                  : shownName(person)}{" "}
                says they live in your flat. They could change your bookings.
              </p>
              <button
                type="button"
                data-pending-group="board"
                data-pending-text="Letting them in…"
                style={action}
                onClick={() => admitHere({ person })}
              >
                Let them in
              </button>
              <button
                type="button"
                data-pending-group="board"
                data-pending-text="One moment…"
                style={quiet}
                onClick={() => turnAwayHere({ person })}
              >
                No
              </button>
            </section>
          );
        })}

        {me === undefined && (
          <section aria-label="Your flat" style={bells}>
            <h2 style={bellsTitle}>Which flat is yours?</h2>
            <p style={bellsNote}>
              {own === ""
                ? "You have no profile yet, so neighbors will see only the number of your flat. You can add a name and a picture under Profile in your home."
                : `Your neighbors will see you as ${own}.`}
            </p>
            <div style={bellGrid}>
              {flats.map((flat) => {
                const names = residents.filter((r) =>
                  r.flat === flat.number && r.waiting !== true
                ).map((r) => shownName(r)).join(", ");
                return (
                  <button
                    type="button"
                    data-pending-group="board"
                    data-pending-text="Opening the door…"
                    aria-label={`Flat ${flat.number}, ${
                      names === "" ? "nobody yet" : names
                    }`}
                    style={bell}
                    onClick={() => settleHere({ flat: flat.number })}
                  >
                    <span style={plate}>{flat.number}</span>
                    <span>{names}</span>
                  </button>
                );
              })}
            </div>
          </section>
        )}

        <section aria-label="Machines" style={cards}>
          {machines.map((drumOf) => {
            const full = drumOf.load !== 0;
            const mine = full && drumOf.load === myFlat;
            const line = bookings.filter((b) =>
              b.machine === drumOf.number && nextDay(b, today) === today
            );
            const booked = myFlat !== 0 &&
              line.some((b) => b.flat === myFlat);
            const names = hours.flatMap(({ part }) =>
              line.filter((b) => b.part === part).map((b) =>
                `${household(b.flat, flats, residents)} ${part}`
              )
            ).join(", ");
            return (
              <article style={machine}>
                {drumOf.dryer === true
                  ? <Dryer full={full} />
                  : <Washer full={full} />}
                <div style={machineText}>
                  <h2 style={machineName}>{drumOf.name}</h2>
                  <p role="status" style={machineState}>
                    {!full
                      ? "Empty"
                      : mine
                      ? "Your wash is in"
                      : `In use by ${household(drumOf.load, flats, residents)}`}
                  </p>
                  <p style={queue}>
                    {drumOf.dryer === true
                      ? "No booking needed"
                      : names === ""
                      ? "Nobody booked today"
                      : `Today: ${names}`}
                  </p>
                  {mine && (
                    <button
                      type="button"
                      data-pending-group="board"
                      data-pending-text="Taking your wash out…"
                      style={action}
                      onClick={() =>
                        loadHere({ machine: drumOf.number, inside: false })}
                    >
                      Take my wash out
                    </button>
                  )}
                  {!mine && (booked ||
                    (myFlat !== 0 && !full && drumOf.dryer === true)) &&
                    (
                      <button
                        type="button"
                        data-pending-group="board"
                        data-pending-text="Putting your wash in…"
                        style={action}
                        onClick={() =>
                          loadHere({ machine: drumOf.number, inside: true })}
                      >
                        Put my wash in
                      </button>
                    )}
                </div>
              </article>
            );
          })}
        </section>

        {owner && !machines.some((m) => m.dryer === true) &&
          (
            <p style={ownerLine}>
              <button
                type="button"
                data-pending-group="board"
                data-pending-text="Adding a dryer…"
                style={quiet}
                onClick={addDryer(state)}
              >
                Add a dryer
              </button>
            </p>
          )}

        <section aria-label="Your bookings" style={ownCards}>
          {bookings.filter((b) =>
            myFlat !== 0 && b.flat === myFlat && (b.weekly || b.day >= today)
          ).map((b) => ({
            day: nextDay(b, today),
            part: b.part,
            machine: b.machine,
            weekly: b.weekly,
          })).toSorted((a, b) => a.day - b.day).map(
            (wash) => {
              const moving = held !== undefined && held.day === wash.day &&
                held.part === wash.part && held.machine === wash.machine;
              return (
                <article style={moving ? heldCard : ownCard}>
                  <div style={ownText}>
                    <h2 style={ownLabel}>
                      {moving ? "Moving your wash from" : "Your wash"}
                    </h2>
                    <p style={ownWhen}>{when(wash.day, wash.part, today)}</p>
                    <p style={ownDetail}>
                      {moving
                        ? "Choose a free place on the line."
                        : `${date(wash.day)}, washer ${wash.machine}${
                          wash.weekly ? ", every week" : ""
                        }`}
                    </p>
                  </div>
                  <div style={actions}>
                    {!moving && (
                      <button
                        type="button"
                        data-pending-group="board"
                        data-pending-text="Giving the place back…"
                        style={action}
                        onClick={() =>
                          finishHere({
                            day: wash.day,
                            part: wash.part,
                            machine: wash.machine,
                          })}
                      >
                        {wash.day === today
                          ? "I have finished"
                          : "Give it back"}
                      </button>
                    )}
                    {!moving && (
                      <button
                        type="button"
                        data-pending-group="board"
                        data-pending-text="One moment…"
                        style={quiet}
                        onClick={() =>
                          pick({
                            day: wash.day,
                            part: wash.part,
                            machine: wash.machine,
                          })}
                      >
                        Move
                      </button>
                    )}
                    {!moving && (
                      <button
                        type="button"
                        data-pending-group="board"
                        data-pending-text="Saving…"
                        style={quiet}
                        onClick={() =>
                          repeatHere({
                            place: {
                              day: wash.day,
                              part: wash.part,
                              machine: wash.machine,
                            },
                            weekly: !wash.weekly,
                          })}
                      >
                        {wash.weekly ? "Only this once" : "Every week"}
                      </button>
                    )}
                    {moving && (
                      <button
                        type="button"
                        data-pending-group="board"
                        data-pending-text="One moment…"
                        style={quiet}
                        onClick={putBack(state)}
                      >
                        Leave it there
                      </button>
                    )}
                  </div>
                </article>
              );
            },
          )}
        </section>

        <section aria-label="The week" style={week}>
          {days.map(({ ahead }) => {
            const day = today + ahead;
            const name = weekday(day);
            const hung = bookings.filter((b) => nextDay(b, today) === day)
              .map((b) => {
                const example = exampleIn(b.flat, flats);
                return {
                  part: b.part,
                  machine: b.machine,
                  flat: b.flat,
                  name: example === ""
                    ? peopleIn(b.flat, residents)
                    : `${example}*`,
                  look: cloth(b.flat, myFlat, example !== ""),
                };
              });
            const done = finished.filter((f) => f.day === today && ahead === 0)
              .map((f) => ({
                part: f.part,
                machine: f.machine,
                name: peopleIn(f.flat, residents),
              }));
            const at = (part: Part, machine: number) => {
              const wash = hung.find((w) =>
                w.part === part && w.machine === machine
              );
              const before = done.find((f) =>
                f.part === part && f.machine === machine
              );
              return {
                day,
                part,
                machine,
                label: `${name} ${part}, machine ${machine}`,
                flat: wash === undefined ? 0 : wash.flat,
                name: wash === undefined ? "" : wash.name,
                look: wash === undefined ? "" : wash.look,
                before: before === undefined ? "" : before.name,
              };
            };
            // A list inside a list cannot use the values of the outer row, so
            // each place says for itself which day and part it is.
            const lines =
              (["morning", "midday", "afternoon", "evening"] as Part[]).map((
                part,
              ) => {
                const time = hours.find((h) => h.part === part);
                return {
                  part,
                  from: time?.from ?? 0,
                  until: time?.until ?? 0,
                  first: at(part, 1),
                  second: at(part, 2),
                };
              });
            return (
              <article style={ahead === 0 ? todayColumn : dayColumn}>
                <h2 style={ahead === 0 ? todayName : dayName}>
                  {ahead === 0 ? "Today" : name}
                  <span style={dayDate}>{date(day)}</span>
                </h2>
                <div style={lanes}>
                  <span>washer 1</span>
                  <span>washer 2</span>
                </div>
                {lines.map((line) => (
                  <div>
                    <h3 style={partName}>
                      {line.part} {line.from}–{line.until}
                    </h3>
                    <div style={clothesline}>
                      {[line.first, line.second].map((place) =>
                        place.flat === 0
                          ? (
                            <button
                              type="button"
                              data-pending-group="board"
                              data-pending-text={lifted
                                ? "Moving your wash…"
                                : "Booking…"}
                              disabled={myFlat === 0}
                              aria-label={`${
                                lifted ? "Move to" : "Book"
                              } ${place.label}`}
                              style={lifted ? target : free}
                              onClick={() =>
                                takeHere({
                                  day: place.day,
                                  part: place.part,
                                  machine: place.machine,
                                })}
                            >
                              {lifted ? "here" : "free"}
                              {place.before !== "" && (
                                <span style={doneBy}>✓ {place.before}</span>
                              )}
                            </button>
                          )
                          : (
                            <div style={place.look}>
                              <span style={leftPeg} />
                              <span style={rightPeg} />
                              <span style={flatNumber}>{place.flat}</span>
                              <span style={flatName}>{place.name}</span>
                            </div>
                          )
                      )}
                    </div>
                  </div>
                ))}
              </article>
            );
          })}
        </section>

        <div style={waiting}>
          <span
            role="status"
            data-pending-output="board"
            style={waitingText}
          />
        </div>

        <section aria-label="Neighbors" style={neighbors}>
          {residents.filter((r) => r.waiting !== true).map((person) => {
            const picture = face(person);
            const name = shownName(person);
            return (
              <div style={neighbor}>
                <span style={person.flat === myFlat ? ownPlate : plate}>
                  {person.flat}
                </span>
                {(picture === undefined ? [] : [{ file: picture }]).map((f) => (
                  <span style={portrait}>
                    {name.slice(0, 1)}
                    <img src={f.file} alt="" style={photo} />
                  </span>
                ))}
                <span>{name}</span>
                {owner && person !== me && (
                  <button
                    type="button"
                    data-pending-group="board"
                    data-pending-text="One moment…"
                    aria-label={`Remove ${name}`}
                    style={change}
                    onClick={() => evictHere({ person })}
                  >
                    Remove
                  </button>
                )}
              </div>
            );
          })}
        </section>

        {flats.some((f) => f.name !== "") && (
          <section aria-label="Example neighbors" style={exampleBox}>
            <p style={exampleText}>
              The pale laundry, marked with *, belongs to example neighbors, who
              show how a full week looks. Example neighbors leave a flat when
              somebody moves in.
            </p>
            {owner && (
              <button
                type="button"
                data-pending-group="board"
                data-pending-text="Taking the examples down…"
                style={quiet}
                onClick={clearExamples(state)}
              >
                Take the examples down
              </button>
            )}
          </section>
        )}
      </div>
    ),
  };
});
