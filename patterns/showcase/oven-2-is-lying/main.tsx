/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */
/**
 * A bakery's room, with what two shifts that never meet know about it. People
 * appear with the names in their own profiles.
 *
 * Start it with at least one principal in `bakers` and one in `repairers`. While
 * either list is empty, nobody can do anything in the room. The lists cannot
 * change later. `example.json` holds an invented bakery: send its two parts
 * to the verbs that name them. A baker can cover the drawing with a photo of the
 * real room, below the whiteboard.
 */

import {
  guest,
  pattern,
  type PatternState,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

import { centerOf } from "./camera.ts";
import {
  addBakerPin,
  addSharedPin,
  BAKER,
  bakerShows,
  BOARD,
  cardAt,
  closeCard,
  comeIn,
  confirmBakerPin,
  confirmSharedPin,
  DOUBT,
  doubtBakerPin,
  doubtSharedPin,
  drag,
  FIX,
  fixBakerPin,
  fixSharedPin,
  furnishBakers,
  furnishShared,
  giveJob,
  hangRoomPhoto,
  LEAVE,
  leave,
  leaveWithLine,
  LOOK,
  MOVE,
  moveBakerPin,
  moveSharedPin,
  onlyBakers,
  openBakerPin,
  openSharedPin,
  PIN,
  pinHere,
  press,
  pressEarly,
  readBoard,
  removeBakerPin,
  removeSharedPin,
  reopenBakerPin,
  reopenSharedPin,
  repairToo,
  ROOM,
  SHARED,
  sharedShows,
  sheetReady,
  showDrawing,
  signOff,
  slideAcross,
  slideDown,
  standAt,
  startLeaving,
  startPin,
  stepBack,
  stepCloser,
  takeBakerPhoto,
  takeSharedPhoto,
  walkTo,
  write,
  writeBaker,
  writeShared,
  zoomBy,
} from "./handlers.ts";
import {
  BakerFacts,
  BakerLine,
  BoardLine,
  SharedFacts,
  SharedLine,
} from "./facts.tsx";
import {
  ACTIONS,
  boardText,
  BODY,
  card,
  choice,
  DRAFT_DOT,
  draftMark,
  EARLY,
  FIELD,
  FIELD_LABEL,
  HEADING,
  HINT,
  NAME_OF_ROOM,
  NEWS,
  onlyFor,
  OPENING,
  openRing,
  OWN_INITIALS,
  PAGE,
  PHOTO,
  picture,
  pinButton,
  pinLabel,
  placeButton,
  PLACES,
  PRIMARY,
  PRIMARY_WIDE,
  QUIET,
  RANGE,
  ROOM_PHOTO,
  SAYING,
  SCENE,
  SECONDARY,
  SECONDARY_WIDE,
  SHEET,
  SIDE,
  SLIDER,
  STAGE,
  TEXT,
  TEXT_BELOW,
  TOP,
  TOUCH_SHEET,
  VIEW_BUTTON,
  VIEW_CONTROLS,
  WARNING,
  WORK,
} from "./look.ts";
import { initialsOf, isThem, ownName, waitsFor, withJob } from "./people.ts";
import { Room } from "./room/room.tsx";
import { Spoon } from "./room/spoon.tsx";
import type { State } from "./schemas.ts";
import { stationAt, stationName } from "./stations.ts";
import type { TouchContract } from "./iframe-surface/contract.ts";
import {
  dateLine,
  describePin,
  dotOf,
  headOf,
  isNewTo,
  shorten,
  signedBy,
  signOf,
  tellNews,
  tellNote,
  trust,
  warning,
  whereIs,
} from "./words.ts";

/** Feels where the picture is pressed and dragged. It draws nothing. */
const Touch = guest<TouchContract>({
  document: "./iframe-surface/guest.html",
  script: "./iframe-surface/guest.js",
});

export default pattern((s: PatternState<State>, { viewer, utcDay }) => {
  const isBaker = s.bakers.includes(viewer);
  const name = ownName(s.profile, viewer);
  const isWorker = isBaker || s.repairers.includes(viewer);
  const here = stationAt(centerOf(s.alongX, s.zoom));
  const pressed = cardAt(s.front, s.turn, s.bakerAt, s.sharedAt);
  // A pin that is moving keeps its card while someone presses the picture.
  const moving = s.bakerAt > s.sharedAt
    ? s.bakerStep === MOVE
    : s.sharedStep === MOVE;
  const front = moving
    ? cardAt(pressed, s.closedAt, s.bakerAt, s.sharedAt)
    : pressed;

  const stand = standAt(s);
  const walk = walkTo(s);
  const pinBaker = addBakerPin(s);
  const pinShared = addSharedPin(s);

  const showBaker = openBakerPin(s);
  const trueBaker = confirmBakerPin(s);
  const unsureBaker = doubtBakerPin(s);
  const fixedBaker = fixBakerPin(s);
  const backBaker = reopenBakerPin(s);
  const putBaker = moveBakerPin(s);
  const dropBaker = removeBakerPin(s);

  const showShared = openSharedPin(s);
  const trueShared = confirmSharedPin(s);
  const unsureShared = doubtSharedPin(s);
  const fixedShared = fixSharedPin(s);
  const backShared = reopenSharedPin(s);
  const putShared = moveSharedPin(s);
  const dropShared = removeSharedPin(s);

  return {
    [TITLE]: "Oven 2 Is Lying",

    people: s.people,
    bakerPins: s.bakerPins,
    bakerNotes: s.bakerNotes,
    whiteboard: s.whiteboard,
    sharedPins: s.sharedPins,
    sharedNotes: s.sharedNotes,

    press: press(s),
    addBakerPin: pinBaker,
    addSharedPin: pinShared,
    comeIn: comeIn(s),
    giveJob: giveJob(s),
    furnishShared: furnishShared(s),
    furnishBakers: furnishBakers(s),
    leave: leave(s),
    leaveWithLine: leaveWithLine(s),

    showDrawing: showDrawing(s),

    [UI]: (
      <main style={PAGE}>
        <header style={TOP}>
          <h1 style={NAME_OF_ROOM}>Tallow Street Bakery</h1>
          {s.people.filter((one) => isThem(one, viewer)).map((one) => (
            <span>
              <span style={OWN_INITIALS}>
                {initialsOf(name)}
              </span>{" "}
              {withJob(name, one.job)}
            </span>
          ))}
        </header>

        <div style={BODY}>
          <section style={SCENE} aria-label="The room">
            {
              /* Where someone stands is private. A private style makes every
              event of the same record private, but not those of the rows
              inside. So the picture and the cards hang on the row of the
              person who looks, and the frame on another such row inside. */
            }
            {s.people.filter((one) => isThem(one, viewer)).map((_) => (
              <div style={STAGE}>
                <div style={OPENING}>
                  <div style={picture(s.alongX, s.alongY, s.zoom, s.glides)}>
                    <div style={SHEET}>
                      <Room />
                    </div>
                    {isBaker ? <Spoon /> : null}
                    {s.roomPhotos.map((photo) => (
                      <img
                        src={photo.file}
                        alt="Photo of the room"
                        style={ROOM_PHOTO}
                      />
                    ))}
                    {s.people.filter((me) =>
                      me.principal === viewer
                    ).map((
                      _,
                    ) => (
                      <div style={TOUCH_SHEET}>
                        <Touch
                          label="The room. Press a place to put a pin there."
                          onPress={press(s)}
                          onDrag={drag(s)}
                          onStep={zoomBy(s)}
                          onReady={sheetReady(s)}
                        />
                        {s.feels ? null : (
                          <button
                            type="button"
                            aria-label="Put a pin in the picture"
                            style={EARLY}
                            onClick={pressEarly(s)}
                            data-pending-group="room"
                            data-pending-text="One moment…"
                          >
                          </button>
                        )}
                      </div>
                    ))}

                    {isBaker
                      ? (
                        <div>
                          {s.whiteboard.toSorted((a, b) => b.at - a.at).slice(
                            0,
                            1,
                          ).map((line) => (
                            <button
                              type="button"
                              aria-label={`Whiteboard. ${line.by} wrote: ${line.text}`}
                              style={boardText(s.zoom)}
                              onClick={readBoard(s)}
                            >
                              {line.text} – {line.by}
                            </button>
                          ))}
                          <div style={onlyFor(front, BAKER)}>
                            {s.bakerPins.filter((pin) => pin === s.openBaker)
                              .map((pin) => <div style={openRing(pin)}></div>)}
                          </div>
                          {s.bakerPins.toSorted((a, b) => a.x - b.x).map((
                            pin,
                          ) => (
                            <button
                              type="button"
                              aria-label={describePin(
                                pin,
                                utcDay,
                                s.leftAt,
                                viewer,
                              )}
                              style={pinButton(pin)}
                              onClick={() => showBaker({ pin, step: LOOK })}
                              data-pending-group="room"
                              data-pending-text="Reading the pin…"
                            >
                              <span
                                style={headOf(pin, utcDay, s.leftAt, viewer)}
                              >
                                {signOf(pin, utcDay)}
                              </span>
                              <span style={pinLabel(pin.y)}>
                                {shorten(pin.text)}
                              </span>
                            </button>
                          ))}
                        </div>
                      )
                      : null}

                    {isWorker
                      ? (
                        <div>
                          <div style={onlyFor(front, SHARED)}>
                            {s.sharedPins.filter((pin) => pin === s.openShared)
                              .map((pin) => <div style={openRing(pin)}></div>)}
                          </div>
                          {s.sharedPins.toSorted((a, b) => a.x - b.x).map((
                            pin,
                          ) => (
                            <button
                              type="button"
                              aria-label={describePin(
                                pin,
                                utcDay,
                                s.leftAt,
                                viewer,
                              )}
                              style={pinButton(pin)}
                              onClick={() => showShared({ pin, step: LOOK })}
                              data-pending-group="room"
                              data-pending-text="Reading the pin…"
                            >
                              <span
                                style={headOf(pin, utcDay, s.leftAt, viewer)}
                              >
                                {signOf(pin, utcDay)}
                              </span>
                              <span style={pinLabel(pin.y)}>
                                {shorten(pin.text)}
                              </span>
                            </button>
                          ))}
                        </div>
                      )
                      : null}

                    {pressed === PIN
                      ? (
                        <div style={draftMark(s.draftX, s.draftY)}>
                          <div style={DRAFT_DOT}></div>
                        </div>
                      )
                      : null}
                  </div>
                </div>

                <div style={VIEW_CONTROLS}>
                  <button
                    type="button"
                    aria-label="Step back"
                    disabled={s.zoom === 0}
                    style={VIEW_BUTTON}
                    onClick={stepBack(s)}
                  >
                    −
                  </button>
                  <button
                    type="button"
                    aria-label="Step closer"
                    disabled={s.zoom > 2}
                    style={VIEW_BUTTON}
                    onClick={stepCloser(s)}
                  >
                    +
                  </button>
                </div>
              </div>
            ))}

            <nav style={PLACES} aria-label="Places in the room">
              {[
                "Shop side",
                "Ovens",
                "Proofer",
                "Table",
                "Mixer",
                "Cold room",
              ].map((place, at) => (
                <button
                  type="button"
                  aria-pressed={at === here}
                  style={placeButton(at === here)}
                  onClick={() => walk({ to: at })}
                >
                  {place}
                </button>
              ))}
              {isBaker
                ? (
                  <div>
                    {s.bakerPins.filter((pin) => pin.fixedAt === 0).map((
                      pin,
                    ) => (
                      <span
                        style={dotOf(pin, utcDay, s.leftAt, viewer)}
                      >
                      </span>
                    ))}
                  </div>
                )
                : null}
              {isWorker
                ? (
                  <div>
                    {s.sharedPins.filter((pin) => pin.fixedAt === 0).map((
                      pin,
                    ) => (
                      <span
                        style={dotOf(pin, utcDay, s.leftAt, viewer)}
                      >
                      </span>
                    ))}
                  </div>
                )
                : null}
            </nav>
          </section>

          <section style={SIDE} aria-label="Card">
            <span
              data-pending-output="room"
              role="status"
              style={SAYING}
            >
            </span>
            {s.people.some((one) => isThem(one, viewer)) ? null : (
              <button
                type="button"
                style={PRIMARY_WIDE}
                onClick={comeIn(s)}
              >
                Come in
              </button>
            )}

            {s.people.filter((one) => isThem(one, viewer)).map((_) => (
              <div>
                <div style={onlyFor(front, PIN)}>
                  <h2 style={HEADING}>What should the next shift know?</h2>
                  <p style={TEXT}>
                    The pin goes here:{" "}
                    {stationName(s.draftX)}. Press the picture again to change
                    the place.
                  </p>
                  {isBaker
                    ? (
                      <div
                        style={ACTIONS}
                        role="group"
                        aria-label="Who can read it"
                      >
                        <button
                          type="button"
                          aria-pressed={!s.draftShared}
                          style={choice(!s.draftShared)}
                          onClick={onlyBakers(s)}
                        >
                          Only bakers read it
                        </button>
                        <button
                          type="button"
                          aria-pressed={s.draftShared}
                          style={choice(s.draftShared)}
                          onClick={repairToo(s)}
                        >
                          The repair person too
                        </button>
                      </div>
                    )
                    : null}
                  <label style={FIELD_LABEL}>
                    What is it?
                    <textarea
                      aria-label="What is it?"
                      placeholder="It says 230. It is 210."
                      value={s.words}
                      style={FIELD}
                      onChange={write(s)}
                    />
                  </label>
                  <button
                    type="button"
                    style={PRIMARY_WIDE}
                    onClick={pinHere(s)}
                    data-pending-group="room"
                    data-pending-text="Pinning it…"
                  >
                    Pin it
                  </button>
                </div>

                {isBaker
                  ? (
                    <div style={card(front === BOARD || front === LEAVE)}>
                      <h2 style={HEADING}>On the whiteboard</h2>
                      {s.whiteboard.toSorted((a, b) => b.at - a.at).slice(0, 6)
                        .map((line) => (
                          <BoardLine
                            by={signedBy(line.by, line.author)}
                            said={line.text}
                            when={`${line.by}, ${
                              dateLine(utcDay, line.at, line.author)
                            }`}
                          />
                        ))}
                    </div>
                  )
                  : null}

                {isBaker
                  ? (
                    <div style={onlyFor(front, BOARD)}>
                      <p style={TEXT_BELOW}>
                        Do you have a wide photo of your own room? It hangs over
                        the drawing for everyone.
                      </p>
                      <cf-file oncf-files={hangRoomPhoto(s)} />
                      <button
                        type="button"
                        style={SECONDARY_WIDE}
                        onClick={showDrawing(s)}
                      >
                        Show the drawing
                      </button>
                    </div>
                  )
                  : null}

                <div style={onlyFor(front, LEAVE)}>
                  {isBaker
                    ? (
                      <div>
                        <label style={FIELD_LABEL}>
                          One line for the next shift?
                          <textarea
                            aria-label="One line for the next shift?"
                            placeholder="Renate is fed. The pigeon is not."
                            value={s.words}
                            style={FIELD}
                            onChange={write(s)}
                          />
                        </label>
                        <button
                          type="button"
                          style={PRIMARY_WIDE}
                          onClick={signOff(s)}
                          data-pending-group="room"
                          data-pending-text="Writing it on the board…"
                        >
                          Write it and go
                        </button>
                      </div>
                    )
                    : null}
                  <button
                    type="button"
                    style={SECONDARY_WIDE}
                    onClick={leave(s)}
                    data-pending-group="room"
                    data-pending-text="Good night…"
                  >
                    Go without a line
                  </button>
                </div>

                {isBaker
                  ? (
                    <div style={onlyFor(front, BAKER)}>
                      {s.bakerPins.filter((pin) => pin === s.openBaker).map((
                        pin,
                      ) => (
                        <article>
                          <BakerFacts
                            place={whereIs(pin)}
                            text={pin.text}
                            warning={warning(pin, utcDay)}
                            trust={trust(pin, utcDay)}
                            by={signedBy(pin.by, pin.author)}
                          />
                          {pin.fixedAt > 0
                            ? (
                              <button
                                type="button"
                                style={SECONDARY_WIDE}
                                onClick={() => backBaker({ pin })}
                                data-pending-group="room"
                                data-pending-text="Opening it again…"
                              >
                                The problem is back
                              </button>
                            )
                            : (
                              <div style={ACTIONS}>
                                <button
                                  type="button"
                                  style={PRIMARY}
                                  onClick={() => trueBaker({ pin })}
                                  data-pending-group="room"
                                  data-pending-text="Writing it down…"
                                >
                                  Still true
                                </button>
                                <button
                                  type="button"
                                  style={SECONDARY}
                                  onClick={() =>
                                    showBaker({ pin, step: DOUBT })}
                                >
                                  Not sure
                                </button>
                                <button
                                  type="button"
                                  style={SECONDARY}
                                  onClick={() => showBaker({ pin, step: FIX })}
                                >
                                  It is fixed
                                </button>
                              </div>
                            )}
                          {s.bakerStep === DOUBT
                            ? (
                              <div style={WORK}>
                                <label style={FIELD_LABEL}>
                                  What did you see?
                                  <textarea
                                    aria-label="What did you see?"
                                    placeholder="It said 62 on Sunday."
                                    value={s.bakerWords}
                                    style={FIELD}
                                    onChange={writeBaker(s)}
                                  />
                                </label>
                                <button
                                  type="button"
                                  style={PRIMARY_WIDE}
                                  onClick={() =>
                                    unsureBaker({ pin, text: s.bakerWords })}
                                  data-pending-group="room"
                                  data-pending-text="Writing it down…"
                                >
                                  Say so
                                </button>
                              </div>
                            )
                            : null}
                          {s.bakerStep === FIX
                            ? (
                              <div style={WORK}>
                                <label style={FIELD_LABEL}>
                                  What did you do?
                                  <textarea
                                    aria-label="What did you do?"
                                    placeholder="Found the pastry brush."
                                    value={s.bakerWords}
                                    style={FIELD}
                                    onChange={writeBaker(s)}
                                  />
                                </label>
                                <p style={TEXT}>
                                  Show the next shift what changed. Take a photo
                                  or choose one.
                                </p>
                                <cf-file oncf-files={takeBakerPhoto(s)} />
                                <button
                                  type="button"
                                  style={PRIMARY_WIDE}
                                  onClick={() =>
                                    fixedBaker({ pin, text: s.bakerWords })}
                                  data-pending-group="room"
                                  data-pending-text="Closing the pin…"
                                >
                                  Close the pin
                                </button>
                              </div>
                            )
                            : null}
                          {s.bakerStep === MOVE
                            ? (
                              <div style={WORK}>
                                <p style={TEXT}>
                                  Press the picture where the pin belongs.
                                </p>
                                <button
                                  type="button"
                                  disabled={s.front !== PIN}
                                  style={PRIMARY_WIDE}
                                  onClick={() =>
                                    putBaker({ pin, x: s.draftX, y: s.draftY })}
                                  data-pending-group="room"
                                  data-pending-text="Moving it…"
                                >
                                  Put it here
                                </button>
                              </div>
                            )
                            : null}
                          <button
                            type="button"
                            style={QUIET}
                            onClick={() => stand({ x: pin.x, y: pin.y })}
                          >
                            Show me where
                          </button>
                          <button
                            type="button"
                            style={QUIET}
                            onClick={() => showBaker({ pin, step: MOVE })}
                          >
                            Move it
                          </button>
                          {pin.author === viewer
                            ? (
                              <button
                                type="button"
                                style={QUIET}
                                onClick={() => dropBaker({ pin })}
                                data-pending-group="room"
                                data-pending-text="Taking it down…"
                              >
                                Take my pin down
                              </button>
                            )
                            : null}
                        </article>
                      ))}
                      {s.bakerPhotos.filter((photo) =>
                        bakerShows(photo, s.openBaker, s.bakerStep, viewer)
                      ).map((photo) => (
                        <img
                          src={photo.file}
                          alt="Photo of the repair"
                          style={PHOTO}
                        />
                      ))}
                      {s.bakerNotes.filter((note) => note.pin === s.openBaker)
                        .toSorted((a, b) => b.at - a.at).map((note) => (
                          <BakerLine
                            by={signedBy(note.who, note.author)}
                            said={tellNote(note)}
                            when={dateLine(utcDay, note.at, note.author)}
                          />
                        ))}
                    </div>
                  )
                  : null}

                {isWorker
                  ? (
                    <div style={onlyFor(front, SHARED)}>
                      {s.sharedPins.filter((pin) => pin === s.openShared).map((
                        pin,
                      ) => (
                        <article>
                          <SharedFacts
                            place={whereIs(pin)}
                            text={pin.text}
                            warning={warning(pin, utcDay)}
                            trust={trust(pin, utcDay)}
                            by={signedBy(pin.by, pin.author)}
                          />
                          {pin.fixedAt > 0
                            ? (
                              <button
                                type="button"
                                style={SECONDARY_WIDE}
                                onClick={() => backShared({ pin })}
                                data-pending-group="room"
                                data-pending-text="Opening it again…"
                              >
                                The problem is back
                              </button>
                            )
                            : (
                              <div style={ACTIONS}>
                                <button
                                  type="button"
                                  style={PRIMARY}
                                  onClick={() => trueShared({ pin })}
                                  data-pending-group="room"
                                  data-pending-text="Writing it down…"
                                >
                                  Still true
                                </button>
                                <button
                                  type="button"
                                  style={SECONDARY}
                                  onClick={() =>
                                    showShared({ pin, step: DOUBT })}
                                >
                                  Not sure
                                </button>
                                <button
                                  type="button"
                                  style={SECONDARY}
                                  onClick={() => showShared({ pin, step: FIX })}
                                >
                                  It is fixed
                                </button>
                              </div>
                            )}
                          {s.sharedStep === DOUBT
                            ? (
                              <div style={WORK}>
                                <label style={FIELD_LABEL}>
                                  What did you see?
                                  <textarea
                                    aria-label="What did you see?"
                                    placeholder="It said 62 on Sunday."
                                    value={s.sharedWords}
                                    style={FIELD}
                                    onChange={writeShared(s)}
                                  />
                                </label>
                                <button
                                  type="button"
                                  style={PRIMARY_WIDE}
                                  onClick={() =>
                                    unsureShared({ pin, text: s.sharedWords })}
                                  data-pending-group="room"
                                  data-pending-text="Writing it down…"
                                >
                                  Say so
                                </button>
                              </div>
                            )
                            : null}
                          {s.sharedStep === FIX
                            ? (
                              <div style={WORK}>
                                <label style={FIELD_LABEL}>
                                  What did you do?
                                  <textarea
                                    aria-label="What did you do?"
                                    placeholder="Found the pastry brush."
                                    value={s.sharedWords}
                                    style={FIELD}
                                    onChange={writeShared(s)}
                                  />
                                </label>
                                <p style={TEXT}>
                                  Show the next shift what changed. Take a photo
                                  or choose one.
                                </p>
                                <cf-file oncf-files={takeSharedPhoto(s)} />
                                <button
                                  type="button"
                                  style={PRIMARY_WIDE}
                                  onClick={() =>
                                    fixedShared({ pin, text: s.sharedWords })}
                                  data-pending-group="room"
                                  data-pending-text="Closing the pin…"
                                >
                                  Close the pin
                                </button>
                              </div>
                            )
                            : null}
                          {s.sharedStep === MOVE
                            ? (
                              <div style={WORK}>
                                <p style={TEXT}>
                                  Press the picture where the pin belongs.
                                </p>
                                <button
                                  type="button"
                                  disabled={s.front !== PIN}
                                  style={PRIMARY_WIDE}
                                  onClick={() =>
                                    putShared({
                                      pin,
                                      x: s.draftX,
                                      y: s.draftY,
                                    })}
                                  data-pending-group="room"
                                  data-pending-text="Moving it…"
                                >
                                  Put it here
                                </button>
                              </div>
                            )
                            : null}
                          <button
                            type="button"
                            style={QUIET}
                            onClick={() => stand({ x: pin.x, y: pin.y })}
                          >
                            Show me where
                          </button>
                          <button
                            type="button"
                            style={QUIET}
                            onClick={() => showShared({ pin, step: MOVE })}
                          >
                            Move it
                          </button>
                          {pin.author === viewer
                            ? (
                              <button
                                type="button"
                                style={QUIET}
                                onClick={() => dropShared({ pin })}
                                data-pending-group="room"
                                data-pending-text="Taking it down…"
                              >
                                Take my pin down
                              </button>
                            )
                            : null}
                        </article>
                      ))}
                      {s.sharedPhotos.filter((photo) =>
                        sharedShows(photo, s.openShared, s.sharedStep, viewer)
                      ).map((photo) => (
                        <img
                          src={photo.file}
                          alt="Photo of the repair"
                          style={PHOTO}
                        />
                      ))}
                      {s.sharedNotes.filter((note) => note.pin === s.openShared)
                        .toSorted((a, b) => b.at - a.at).map((note) => (
                          <SharedLine
                            by={signedBy(note.who, note.author)}
                            said={tellNote(note)}
                            when={dateLine(utcDay, note.at, note.author)}
                          />
                        ))}
                    </div>
                  )
                  : null}

                <div style={onlyFor(front, ROOM)}>
                  {s.asksAgain
                    ? (
                      <p role="status" style={WARNING}>
                        The picture was still loading. Press the place once
                        more.
                      </p>
                    )
                    : null}
                  {isWorker && name === "" && !waitsFor(s.profile)
                    ? (
                      <p style={HINT}>
                        You have no name here yet. Add one under Profile in your
                        home. Until then the others see only your job.
                      </p>
                    )
                    : null}
                  <h2 style={HEADING}>New since your last shift</h2>
                  {isBaker
                    ? (
                      <div>
                        {s.bakerPins.filter((pin) =>
                          isNewTo(pin, s.leftAt, viewer)
                        )
                          .toSorted((a, b) => b.changedAt - a.changedAt).map((
                            pin,
                          ) => (
                            <button
                              type="button"
                              style={NEWS}
                              onClick={() => showBaker({ pin, step: LOOK })}
                              data-pending-group="room"
                              data-pending-text="Reading the pin…"
                            >
                              <strong>{stationName(pin.x)}:</strong>{" "}
                              {tellNews(pin)}
                            </button>
                          ))}
                      </div>
                    )
                    : null}
                  {isWorker
                    ? (
                      <div>
                        {s.sharedPins.filter((pin) =>
                          isNewTo(pin, s.leftAt, viewer)
                        )
                          .toSorted((a, b) => b.changedAt - a.changedAt).map((
                            pin,
                          ) => (
                            <button
                              type="button"
                              style={NEWS}
                              onClick={() => showShared({ pin, step: LOOK })}
                              data-pending-group="room"
                              data-pending-text="Reading the pin…"
                            >
                              <strong>{stationName(pin.x)}:</strong>{" "}
                              {tellNews(pin)}
                            </button>
                          ))}
                        <p style={TEXT}>
                          Press a pin to read it. A question mark means that it
                          may no longer be true. Press anywhere else in the
                          picture to leave a pin. {s.roomPhotos.length === 0
                            ? "The picture is a drawing of an invented bakery."
                            : ""}
                        </p>
                        <div style={ACTIONS}>
                          <button
                            type="button"
                            style={SECONDARY}
                            onClick={startPin(s)}
                          >
                            Leave a pin
                          </button>
                          <button
                            type="button"
                            style={PRIMARY}
                            onClick={startLeaving(s)}
                          >
                            My shift is over
                          </button>
                        </div>
                      </div>
                    )
                    : (
                      <p style={TEXT}>
                        Only the people who work here can read the pins.
                      </p>
                    )}
                </div>

                <div style={card(front === PIN || moving && front !== ROOM)}>
                  <label style={SLIDER}>
                    Left or right
                    <input
                      aria-label="Left or right"
                      type="range"
                      value={`${s.draftX * 100}`}
                      style={RANGE}
                      onInput={slideAcross(s)}
                    />
                  </label>
                  <label style={SLIDER}>
                    Up or down
                    <input
                      aria-label="Up or down"
                      type="range"
                      value={`${s.draftY * 100}`}
                      style={RANGE}
                      onInput={slideDown(s)}
                    />
                  </label>
                </div>

                <div style={card(front !== ROOM)}>
                  <button type="button" style={QUIET} onClick={closeCard(s)}>
                    Back to the room
                  </button>
                </div>
              </div>
            ))}
          </section>
        </div>
      </main>
    ),
  };
});
