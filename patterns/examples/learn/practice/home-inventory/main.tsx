/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * A floor plan that knows what is in which room, what it is worth, and where
 * the receipt is. For the day when the insurance asks.
 *
 * Practice for level 2. Uses what 06, 07, 08 and 10 show. `home.ts` has the
 * starting things and the look of the plan.
 */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSession,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";
import {
  dollars,
  doorStyle,
  editStyle,
  inputStyle,
  labelStyle,
  planStyle,
  receiptStyle,
  type Room,
  roomStyle,
  rowStyle,
  type StartingThings,
  type Thing,
} from "./home.ts";

interface State {
  things: Default<Thing[], StartingThings>;

  // What this tab looks at. Without a room, it shows what lacks a receipt.
  room: PerSession<Default<Room | "", "Living room">>;
  selected: PerSession<Thing | undefined>;

  /** Whether the page asks if the selected thing should really go. */
  asking: PerSession<Default<boolean, false>>;
}

const openRoom = handler<{ room: Room | "" }, State>(({ room }, s) => {
  s.room = room;
  s.selected = undefined;
  s.asking = false;
});

const select = handler<{ thing?: Thing }, State>(({ thing }, s) => {
  s.selected = thing;
  s.asking = false;
});

const add = handler<{ name: string; room: Room }, State>((e, s) => {
  const name = e.name.trim();
  if (name === "") throw new Error("Write what it is.");
  s.things.push({ name, room: e.room, worth: 0, receipt: "" });
  s.selected = s.things.at(-1);
  s.asking = false;
});

const rename = handler<{ thing: Thing; name: string }, State>((e) => {
  if (e.name.trim() === "") throw new Error("A thing needs a name.");
  e.thing.name = e.name.trim();
});

const setWorth = handler<{ thing: Thing; worth: string }, State>((e) => {
  const worth = Number(e.worth);
  // `Number` makes 0 of an empty field.
  if (
    e.worth.trim() === "" || !Number.isInteger(worth) || worth < 0 ||
    worth > 10000000
  ) {
    throw new Error("Enter whole dollars, such as 250.");
  }
  e.thing.worth = worth;
});

const setReceipt = handler<{ thing: Thing; receipt: string }, State>((e) => {
  e.thing.receipt = e.receipt.trim();
});

const carry = handler<{ thing: Thing; room: Room }, State>((e) => {
  e.thing.room = e.room;
});

const ask = handler<{ asking: boolean }, State>(({ asking }, s) => {
  s.asking = asking;
});

const remove = handler<{ thing: Thing }, State>(({ thing }, s) => {
  s.selected = undefined;
  s.asking = false;
  s.things.remove(thing);
});

function countText(count: number): string {
  if (count === 0) return "Empty";
  return count === 1 ? "1 thing" : `${count} things`;
}

export default pattern((s: PatternState<State>) => {
  const rooms: Room[] = [
    "Kitchen",
    "Living room",
    "Bathroom",
    "Hall",
    "Study",
    "Bedroom",
    "Cellar",
  ];
  const room = s.room;
  const total = s.things.reduce((sum, thing) => sum + thing.worth, 0);
  const missing = s.things.filter((thing) => thing.receipt === "").length;
  // The selected thing stays in the list until "Done", also if it has got its
  // receipt or its new room in the meantime.
  const shown = s.things.filter((thing) =>
    thing === s.selected ||
    (room === "" ? thing.receipt === "" : thing.room === room)
  );
  return {
    things: s.things,
    shown: shown.map((thing) => thing.name),
    total,
    missing,
    add: add(s),
    rename: rename(s),
    setWorth: setWorth(s),
    [TITLE]: "Home inventory",
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#8a5a00", dark: "#f2c14e" } }}>
        <div style="display:grid;grid-template-columns:repeat(auto-fit, minmax(19rem, 1fr));align-items:start;gap:1.5rem 2.5rem;box-sizing:border-box;width:100%;max-width:64rem;margin:0 auto;padding:1.5rem 1rem">
          <section aria-label="Floor plan" style="display:grid;gap:1rem">
            <div style="display:flex;flex-wrap:wrap;align-items:center;justify-content:space-between;gap:0.5rem">
              <h1 style="margin:0;font-size:1.25rem">
                {dollars(total)} under one roof
              </h1>
              <cf-button
                variant={room === "" ? "solid" : "outline"}
                aria-label={`${missing} without a receipt`}
                aria-pressed={room === ""}
                onClick={() =>
                  openRoom(s)({ room: "" })}
              >
                {missing} without a receipt
              </cf-button>
            </div>
            <div style={planStyle}>
              {rooms.map((each) => {
                const inside = s.things.filter((t) => t.room === each);
                const count = countText(inside.length);
                return (
                  <button
                    type="button"
                    aria-label={`${each}: ${count}`}
                    aria-pressed={each === room}
                    style={roomStyle(each, each === room)}
                    onClick={() => openRoom(s)({ room: each })}
                  >
                    <strong>{each}</strong>
                    <span>{count}</span>
                    <span>
                      {dollars(inside.reduce((sum, t) => sum + t.worth, 0))}
                    </span>
                    <span style={doorStyle(each)} />
                  </button>
                );
              })}
            </div>
          </section>
          <section aria-label="Things">
            <h2 style="margin:0 0 0.5rem;font-size:1.25rem">
              {room === "" ? "Without a receipt" : room}
            </h2>
            {shown.map((thing) =>
              thing === s.selected
                ? (
                  <div style={editStyle}>
                    <label style={labelStyle}>
                      What it is
                      <input
                        aria-label="What it is"
                        style={inputStyle}
                        value={thing.name}
                        onChange={(e) => rename(s)({ thing, name: e.value })}
                      />
                    </label>
                    <label style={labelStyle}>
                      Where the receipt is
                      <input
                        aria-label="Where the receipt is"
                        placeholder="A folder, a mail, a photo"
                        style={inputStyle}
                        value={thing.receipt}
                        onChange={(e) =>
                          setReceipt(s)({ thing, receipt: e.value })}
                      />
                    </label>
                    <label style={labelStyle}>
                      Worth in dollars
                      <input
                        aria-label="Worth in dollars"
                        type="number"
                        style={inputStyle}
                        value={String(thing.worth)}
                        onChange={(e) => setWorth(s)({ thing, worth: e.value })}
                      />
                    </label>
                    <div
                      role="group"
                      aria-label="Room"
                      style="display:flex;flex-wrap:wrap;align-items:center;gap:0.25rem;font-size:0.875rem"
                    >
                      Room
                      {rooms.map((each) => (
                        <cf-button
                          size="sm"
                          variant={each === thing.room ? "solid" : "ghost"}
                          aria-label={`Carry to: ${each}`}
                          aria-pressed={each === thing.room}
                          onClick={() => carry(s)({ thing, room: each })}
                        >
                          {each}
                        </cf-button>
                      ))}
                    </div>
                    {s.asking
                      ? (
                        <div style="display:flex;flex-wrap:wrap;align-items:center;gap:0.5rem">
                          <span style="flex:1">Gone for good?</span>
                          <cf-button onClick={() => remove(s)({ thing })}>
                            Yes, remove it
                          </cf-button>
                          <cf-button
                            variant="outline"
                            onClick={() => ask(s)({ asking: false })}
                          >
                            Keep it
                          </cf-button>
                        </div>
                      )
                      : (
                        <div style="display:flex;justify-content:space-between">
                          <cf-button
                            variant="ghost"
                            color="neutral"
                            onClick={() => ask(s)({ asking: true })}
                          >
                            Remove
                          </cf-button>
                          <cf-button onClick={() => select(s)({})}>
                            Done
                          </cf-button>
                        </div>
                      )}
                  </div>
                )
                : (
                  <button
                    type="button"
                    aria-label={`Change ${thing.name}`}
                    style={rowStyle}
                    onClick={() => select(s)({ thing })}
                  >
                    <strong style="min-width:0">{thing.name}</strong>
                    <span>{dollars(thing.worth)}</span>
                    <span style={receiptStyle(thing.receipt)}>
                      {thing.receipt === ""
                        ? "Where is the receipt?"
                        : thing.receipt}
                    </span>
                  </button>
                )
            )}
            {shown.length === 0 && (
              <p>
                {room === ""
                  ? "Every receipt has its place."
                  : "Nothing here is on the list yet."}
              </p>
            )}
            {room !== "" && (
              <div style="padding-top:1rem">
                <cf-message-input
                  aria-label="Something else in this room"
                  placeholder="Something else in this room"
                  buttonText="Add"
                  oncf-send={(e) => add(s)({ name: e.message, room })}
                />
              </div>
            )}
          </section>
        </div>
      </cf-theme>
    ),
  };
});
