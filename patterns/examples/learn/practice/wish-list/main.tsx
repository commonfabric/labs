/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * Wishes for a birthday. The guests agree here on who gives what, alone or
 * together, and the person who wishes does not learn that something is taken.
 *
 * Practice for level 8. Uses what 11, 21, 24 and 36 show. To install it, give
 * `cf instantiate` the empty list of guests: `--bindings '{"givers":[]}'`.
 *
 * What is protected: the server sends a promise only to the guests. The person
 * who wishes can try this, and gets "not-found" with and without promises:
 *
 *     cf read <address of the page>/promises
 *
 * Their page gets no data when somebody promises something. They can cross out a
 * wish whether it is taken or not, and a press of theirs on "I get this one" is
 * refused with the same words each time. Nobody becomes a guest on their own
 * except the first one. So nobody can change sides, not even with `cf undo`,
 * unless a guest lets them in.
 *
 * What is not protected:
 *
 * - An owner of the space can get at the promises. They become a guest with
 *   `cf bind` on `givers`, with a new version of this pattern, or if they take
 *   back with `cf undo` that the first guest gives a present, and then press "I
 *   give a present" first. Whoever made the page can use `cf bind` too, even if
 *   they no longer own the space. The page warns while the person who wishes is a
 *   guest, and not after they have put the list back. After `cf undo` it only
 *   shows their name among the guests. If they own the space, the guests can read
 *   that here. Somebody else has to make the page if the secret matters.
 * - Each change of the space has a number, and `cf read` shows the latest one. It
 *   grows with a promise too, and also if a guest takes one back. An owner sees
 *   the times in "History" on the page. Neither says what has changed.
 * - Whoever wrote down a wish can make it vanish with `cf undo`, also if it is
 *   taken. Nothing tells the guests.
 * - Everybody sees who the guests are. A guest can tell the secret, and can let
 *   in the wrong person.
 * - Two guests who press at the same moment both get the wish. The page tells
 *   both of them. `promise` in `handlers.ts` says why it does not check this.
 * - People choose their own names, so somebody could call themselves Ben.
 * - Whoever runs the server can read its files.
 */

import {
  members,
  myRole,
  pattern,
  type PatternState,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

import { Join, join } from "../../join.tsx";
import { nameOf } from "../../people.ts";
import { Cake } from "./cake.tsx";
import { Examples } from "./examples.tsx";
import {
  chooseHearts,
  chooseSticker,
  clearForm,
  iGive,
  itIsMyBirthday,
  letIn,
  notMyBirthday,
  promise,
  setCrossed,
  setWriting,
  type State,
  typeNote,
  typeTitle,
  writeDown,
} from "./handlers.ts";
import { Picker } from "./picker.tsx";
import {
  big,
  faint,
  heading,
  line,
  note,
  notes,
  page,
  quiet,
  right,
  row,
  sheet,
  side,
  small,
  stack,
  submit,
  tag,
  tape,
  wishTitle,
} from "./styles.ts";
import { giftOf, heartWords, namesOf } from "./wishes.ts";

export default pattern((s: PatternState<State>, { viewer }) => {
  const role = myRole();
  const canWrite = role === "owner" || role === "writer";
  const joined = canWrite && s.people.some((p) => p.principal === viewer);
  const wisher = s.people.find((p) => p.principal === s.wisher);
  const wishes = joined && s.wisher === viewer;
  const gives = s.givers.includes(viewer);
  const waits = s.asking.includes(viewer);
  const name = wisher === undefined ? "" : nameOf(wisher);
  const wisherOwns = members().some((m) =>
    m.subject === s.wisher && m.role === "owner"
  );
  const wisherReads = s.givers.some((giver) => giver === s.wisher);
  const open = s.wishes.filter((wish) => !wish.crossed).length;
  return {
    people: s.people,
    wishes: s.wishes,
    givers: s.givers,
    promises: s.promises,
    join: join(s),
    itIsMyBirthday: itIsMyBirthday(s),
    notMyBirthday: notMyBirthday(s),
    iGive: iGive(s),
    letIn: letIn(s),
    asking: s.asking,
    promise: promise(s),
    setCrossed: setCrossed(s),
    writeDown: writeDown(s),
    chooseSticker: chooseSticker(s),
    chooseHearts: chooseHearts(s),
    [TITLE]: "Birthday wishes",
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#b02a6b", dark: "#ff9dc8" } }}>
        <div style={page}>
          <Cake name={name} candles={open} />

          {!canWrite && (
            <p style={quiet}>You can read the wishes, but not write here.</p>
          )}
          <Join
            why="Is it your birthday, or do you give a present? First write your name."
            people={s.people}
            profile={s.profile}
            join={join(s)}
          />

          {joined && !wishes && !gives && !waits && (
            <section aria-label="What brings you here" style={stack}>
              <h2 style={heading}>What brings you here?</h2>
              <div style={row}>
                {s.wisher === undefined && (
                  <cf-button
                    size="lg"
                    color="primary"
                    variant="outline"
                    onClick={itIsMyBirthday(s)}
                  >
                    🎂 It is my birthday
                  </cf-button>
                )}
                <cf-button
                  size="lg"
                  color="primary"
                  variant="solid"
                  onClick={iGive(s)}
                >
                  🎁 I give a present
                </cf-button>
              </div>
              <p style={quiet}>
                Whoever gives a present sees who gives what. Do not press that
                if it is your birthday.
              </p>
            </section>
          )}
          {waits && (
            <div style={stack}>
              <p role="status" aria-label="Waiting" style={quiet}>
                🚪 {namesOf(s.people, s.givers)}{" "}
                can let you in. Until then you do not see what is taken, so ask
                before you buy something.
              </p>
              {joined && s.wisher === undefined && (
                <div style={right}>
                  <cf-button
                    size="sm"
                    variant="ghost"
                    onClick={itIsMyBirthday(s)}
                  >
                    No, it is my birthday
                  </cf-button>
                </div>
              )}
            </div>
          )}

          {wishes && (
            <div style={stack}>
              <p style={quiet}>
                Your guests can agree here on who gives what. You do not see any
                of that, so nothing spoils the surprise.
              </p>
              {
                /* At the right. "I give a present" comes to lie at the left, and
                  the second press of a double click must not meet it. */
              }
              {s.givers.length === 0 && (
                <div style={right}>
                  <cf-button
                    size="sm"
                    variant="ghost"
                    onClick={notMyBirthday(s)}
                  >
                    It is not my birthday
                  </cf-button>
                </div>
              )}
              {s.givers.length > 0 && (
                <p style={quiet}>
                  If it is not your birthday, {namesOf(s.people, s.givers)}{" "}
                  can change that.
                </p>
              )}
            </div>
          )}

          {gives && (
            <section aria-label="The guests" style={stack}>
              <p style={quiet}>
                🤫 {namesOf(s.people, s.givers)} can see who gives what.
                {name !== "" && !wisherReads && ` ${name} cannot.`}
              </p>
              {wisherReads && (
                <p role="alert" style="margin:0">
                  ⚠️ Somebody has let {name} read the promises.
                </p>
              )}
              {wisherOwns && (
                <p role="note" aria-label="Owner" style={quiet}>
                  {name}{" "}
                  owns this space, and an owner can get at the promises with a
                  program. For a real secret, somebody else has to make the
                  page.
                </p>
              )}
              {joined &&
                s.people.filter((p) => s.asking.includes(p.principal)).map((
                  person,
                ) => (
                  <div style={row}>
                    <span style="min-width:0;overflow-wrap:anywhere">
                      🚪 {person.name}{" "}
                      wants to give a present too. Then they see who gives what.
                    </span>
                    <cf-button
                      size="sm"
                      color="primary"
                      variant="solid"
                      aria-label={`Let ${person.name} in`}
                      onClick={() => letIn(s)({ person })}
                    >
                      Let them in
                    </cf-button>
                  </div>
                ))}
              {
                /* At the right, because "No, it is my birthday" comes to lie at
                  the left. */
              }
              {joined && wisher !== undefined && (
                <div style={right}>
                  <cf-button
                    size="sm"
                    variant="ghost"
                    onClick={notMyBirthday(s)}
                  >
                    It is not the birthday of {name}
                  </cf-button>
                </div>
              )}
              {joined && s.wisher === undefined && s.givers.length === 1 && (
                <div>
                  <cf-button
                    size="sm"
                    variant="ghost"
                    onClick={itIsMyBirthday(s)}
                  >
                    No, it is my birthday
                  </cf-button>
                </div>
              )}
              {joined && (
                <div style={right}>
                  <cf-button
                    size="sm"
                    variant="outline"
                    aria-pressed={s.writing}
                    onClick={() => setWriting(s)({ writing: !s.writing })}
                  >
                    Write down a wish that you heard
                  </cf-button>
                </div>
              )}
            </section>
          )}

          {(wishes || (joined && gives && s.writing)) && (
            <form
              role="form"
              aria-label="Write a wish"
              onSubmit={clearForm(s)}
              style={sheet}
            >
              <label style={stack}>
                <span style={heading}>
                  {wishes ? "I wish for…" : "The wish is…"}
                </span>
                <input
                  aria-label="The wish"
                  placeholder="a kite that looks like a dragon"
                  style={line}
                  value={s.title}
                  onInput={typeTitle(s)}
                />
              </label>
              <Picker
                sticker={s.sticker}
                hearts={s.hearts}
                chooseSticker={chooseSticker(s)}
                chooseHearts={chooseHearts(s)}
              />
              <label style={stack}>
                <span>What should people know?</span>
                <input
                  aria-label="Note"
                  placeholder="the color, the size, where you saw it"
                  style={line}
                  value={s.note}
                  onInput={typeNote(s)}
                />
              </label>
              <div>
                <button
                  type="submit"
                  style={submit}
                  onClick={() => writeDown(s)({})}
                >
                  Put it on the list
                </button>
              </div>
            </form>
          )}

          {s.wishes.length === 0 && <Examples title="It can look like this" />}

          <section aria-label="Wishes" style={notes}>
            {s.wishes.toReversed().map((wish) => {
              const gift = gives
                ? giftOf(s.promises, s.people, wish, viewer)
                : undefined;
              return (
                <div
                  role="group"
                  aria-label={wish.title}
                  style={note(wish.sticker, wish.crossed)}
                >
                  <div style={tape} />
                  <div style="display:flex;align-items:center;gap:0.75rem;min-width:0">
                    <span aria-hidden="true" style={big}>{wish.sticker}</span>
                    <h2 style={wishTitle(wish.crossed)}>{wish.title}</h2>
                  </div>
                  <span title={heartWords(wish.hearts)}>
                    {"💗".repeat(wish.hearts)}
                  </span>
                  {wish.note !== "" && (
                    <p style="margin:0;overflow-wrap:anywhere">{wish.note}</p>
                  )}
                  {wish.by !== s.wisher && (
                    <p style={quiet}>
                      Written down by {namesOf(s.people, [wish.by])}
                    </p>
                  )}
                  {gift !== undefined && (
                    // The sentence is below the buttons and "Not me" is always
                    // there, so that no button moves under a double click.
                    <div style={tag}>
                      {joined && (!gift.taken || gift.mine !== "no") && (
                        <div style={row}>
                          {!wish.crossed && (
                            <button
                              type="button"
                              aria-label={`I give ${wish.title}`}
                              style={small(gift.mine === "alone")}
                              onClick={() => promise(s)({ wish, how: "alone" })}
                            >
                              I get this one
                            </button>
                          )}
                          {!wish.crossed && (
                            <button
                              type="button"
                              aria-label={`I share ${wish.title}`}
                              style={small(gift.mine === "shared")}
                              onClick={() =>
                                promise(s)({ wish, how: "shared" })}
                            >
                              I share it
                            </button>
                          )}
                          <button
                            type="button"
                            aria-label={`I do not give ${wish.title}`}
                            disabled={gift.mine === "no"}
                            style={faint(gift.mine === "no")}
                            onClick={() => promise(s)({ wish, how: "no" })}
                          >
                            Not me
                          </button>
                        </div>
                      )}
                      <p
                        role="status"
                        aria-label={`Who gives ${wish.title}`}
                        style="margin:0;overflow-wrap:anywhere"
                      >
                        {gift.words}
                      </p>
                    </div>
                  )}
                  {(wishes || wish.by === viewer) && joined && (
                    // On two sides, so a double click never presses both.
                    <div style={side(wish.crossed)}>
                      <button
                        type="button"
                        aria-label={wish.crossed
                          ? `Wish for ${wish.title} again`
                          : `Cross out ${wish.title}`}
                        style={small(false)}
                        onClick={() =>
                          setCrossed(s)({ wish, crossed: !wish.crossed })}
                      >
                        {wish.crossed ? "I wish for it again" : "Cross it out"}
                      </button>
                    </div>
                  )}
                </div>
              );
            })}
          </section>
        </div>
      </cf-theme>
    ),
  };
});
