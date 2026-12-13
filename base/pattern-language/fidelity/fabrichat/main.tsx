// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** FabriChat room manager, conversation and thread drawer. */

// deno-lint-ignore cf-package/no-self-import -- Exercise the public authoring surface.
import {
  handler,
  type Members,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

import type { Attachment } from "./pieces.tsx";
import {
  type Card,
  type Change,
  type Chat,
  type Member,
  type Message,
  MessageRow,
  obliterate,
  type Offer,
  Placement,
  Preview,
  submit,
} from "./rows.tsx";

interface Conversation extends Chat {
  attachments: Members<Attachment>;
}

// The catalog is a single readable space. An offer records intent within it.
const invite = handler<
  { person: Member },
  Pick<Chat, "current" | "rooms" | "members" | "offers">
>(
  ({ person }, s, { issuer }) => {
    const key = s.current;
    const room = s.rooms.find((r) => r.key === key);
    if (
      room === undefined || room.owner !== issuer ||
      room.place.kind === "direct" || !s.members.includes(person)
    ) throw new Error("Cannot offer this room.");
    const actor = person.actor;
    if (
      s.members.some((p) => p.room === key && p.actor === actor) ||
      s.offers.some((o) => o.room === key && o.recipient === actor)
    ) return;
    s.offers.push({ room: key, recipient: actor, sender: issuer });
  },
);

const accept = handler<
  { offer: Offer; name: string },
  Pick<Chat, "current" | "members" | "offers">
>(
  ({ offer, name }, s, { issuer }) => {
    const key = s.current;
    if (
      !s.offers.includes(offer) || offer.recipient !== issuer ||
      offer.room !== key || name.trim() === ""
    ) throw new Error("Offer unavailable.");
    if (!s.members.some((p) => p.room === key && p.actor === issuer)) {
      s.members.push({ room: key, actor: issuer, name });
    }
    s.offers.remove(offer);
  },
);

const earlier = handler<{ count: number }, Pick<Chat, "count">>(
  ({ count }, s) => {
    s.count = count === 30 ? 60 : count === 60 ? 90 : 100;
  },
);

// A room button binds its row key. Resetting session drafts must also work
// when the browser has only the projected labels for the other rooms.
const switchRoom = handler<
  { key: string },
  Pick<
    Chat,
    | "current"
    | "count"
    | "pending"
    | "thread"
    | "picked"
    | "editing"
    | "quote"
    | "draft"
    | "replyDraft"
  >
>(({ key }, s) => {
  s.current = key;
  s.pending = undefined;
  s.count = 30;
  s.thread = undefined;
  s.quote = undefined;
  s.picked = undefined;
  s.editing = undefined;
  s.draft = "";
  s.replyDraft = "";
});

const cancel = handler<void, Pick<Chat, "quote" | "editing" | "pending">>(
  (_, s) => {
    s.quote = undefined;
    s.editing = undefined;
    s.pending = undefined;
  },
);
const detach = handler<void, Pick<Chat, "picked">>((_, s) => {
  s.picked = undefined;
});
const focus = handler<
  { target: Message; close: boolean },
  Pick<Chat, "current" | "messages" | "thread">
>(({ target, close }, s) => {
  if (close) {
    s.thread = undefined;
    return;
  }
  if (
    !s.messages.includes(target) || target.root !== undefined ||
    target.room !== s.current
  ) {
    throw new Error("Invalid root.");
  }
  s.thread = target;
});

const select = handler<
  { target: Message; mode: string },
  Pick<
    Chat,
    | "current"
    | "messages"
    | "pending"
    | "strip"
    | "editing"
    | "picked"
    | "quote"
  >
>(
  ({ target, mode }, s, { issuer }) => {
    if (!s.messages.includes(target) || target.room !== s.current) {
      throw new Error("Message unavailable.");
    }
    if (mode === "delete" || mode === "strip") {
      s.editing = undefined;
      s.quote = undefined;
      s.pending = target;
      s.strip = mode === "strip";
      return;
    }
    s.pending = undefined;
    if (target.status !== "live") {
      throw new Error("Message deleted.");
    }
    if (mode === "edit") {
      if (target.body === undefined || target.body.author !== issuer) {
        throw new Error("Only the author can edit.");
      }
      s.editing = target;
      s.picked = undefined;
      s.quote = undefined;
    } else {
      s.quote = target;
      s.editing = undefined;
    }
  },
);

const togglePiece = handler<
  { message: Message },
  Pick<Chat, "messages" | "current">
>(({ message }, s) => {
  const card = message.card;
  if (
    !s.messages.includes(message) || message.room !== s.current ||
    message.status !== "live" || card === undefined || card.room !== s.current
  ) {
    throw new Error("Attachment unavailable.");
  }
  const item = card.item;
  if (item === undefined) throw new Error("No attachment provider.");
  item.toggle();
  card.pinChanges = card.pinChanges + 1;
});

const choose = handler<
  { card: Card },
  Pick<Chat, "current" | "cards" | "picked">
>(({ card }, s) => {
  if (!s.cards.includes(card) || card.room !== s.current) {
    throw new Error("Attachment unavailable.");
  }
  s.picked = card;
});

const react = handler<
  { message: Message; emoji: string; name: string },
  Pick<Chat, "current" | "messages" | "reactions" | "members">
>(
  ({ message, emoji, name }, s, { issuer }) => {
    const m = message;
    if (
      !s.messages.includes(m) || m.status !== "live" || m.room !== s.current ||
      name.trim() === ""
    ) throw new Error("Reaction unavailable.");
    if (emoji !== "👍" && emoji !== "❤️") {
      throw new Error("Choose a quick reaction.");
    }
    const old = s.reactions.find((r) =>
      r.message === m && r.actor === issuer && r.emoji === emoji
    );
    if (old !== undefined) s.reactions.remove(old);
    else {
      const key = s.current;
      if (!s.members.some((p) => p.room === key && p.actor === issuer)) {
        s.members.push({ room: s.current, actor: issuer, name });
      }
      s.reactions.push({ message: m, actor: issuer, emoji });
    }
  },
);

const input = handler<Change, Pick<Chat, "draft">>(({ detail }, s) => {
  s.draft = detail.value;
});

const keepReply = handler<Change, Pick<Chat, "replyDraft">>(({ detail }, s) => {
  s.replyDraft = detail.value;
});

const clear = handler<void, Pick<Chat, "draft">>((_, s) => {
  s.draft = "";
});

const identify = handler<Change, Pick<Chat, "profile">>(({ detail }, s) => {
  s.profile = detail.value.trim();
});

/** Combines three room placements in one development space. */
export const FabriChat = pattern(
  (s: PatternState<Conversation>, { viewer }) => {
    const name = s.profile;
    const unavailable = name === "";
    const current = s.current;
    const rooms = s.rooms.filter((r) => r.key === current);
    const all = s.messages.filter((m) => m.room === current);
    const main = all.filter((m) => m.root === undefined);

    const likes = new Map<Message, number>();
    const hearts = new Map<Message, number>();
    const loved = new Map<Message, boolean>();
    const mine = new Map<Message, boolean>();
    const reactions = s.reactions;
    for (const reaction of reactions) {
      const target = reaction.message;
      if (reaction.emoji === "👍") {
        likes.set(target, (likes.get(target) ?? 0) + 1);
        if (reaction.actor === viewer) mine.set(target, true);
      } else if (reaction.emoji === "❤️") {
        hearts.set(target, (hearts.get(target) ?? 0) + 1);
        if (reaction.actor === viewer) loved.set(target, true);
      }
    }
    const direct = rooms.some((r) => r.place.kind === "direct");
    const owner = rooms.some((r) => r.owner === viewer);
    const visible = main.slice(-s.count);
    const root = s.thread;
    const quote = s.quote;
    const picked = s.picked;
    const open = switchRoom(s);
    const more = earlier(s);
    const pick = choose(s);
    const pin = togglePiece(s);
    const focusThread = focus(s);
    const act = select(s);
    const toggle = react(s);
    const selected: string =
      "cursor:pointer;font-family:system-ui;border:1px solid var(--accent);border-radius:12px;padding:5px 9px;box-shadow:0 2px 5px #ccd5ec;transition:box-shadow 120ms;background-color:var(--accent);color:white";
    const unselected: string =
      "cursor:pointer;font-family:system-ui;border:1px solid transparent;border-radius:12px;padding:5px 9px;transition:box-shadow 120ms;background-color:#f1f5fa;color:#38527a";

    const post = submit(s);
    const remove = obliterate(s);
    const offerRoom = invite(s);
    const join = accept(s);
    const roster = s.members.filter((p) => p.room === current);
    return {
      [UI]: (
        <div style="--accent:#315cc8;font-family:'Avenir Next',system-ui;display:flex;height:89vh;min-height:480px;color:#203049;background-color:#ffffff;font-size:15px;line-height:1.4">
          <nav style="width:190px;flex-shrink:0;background-color:#eef2fa;padding:16px;border-radius:14px;overflow:auto">
            <h2 style="margin:0;color:#284bb0">
              <svg width="22" height="22" viewBox="0 0 24 24">
                <path fill="#315cc8" d="M2 3 H22 V18 H11 L5 22 V18 H2 Z" />
                <path fill="white" d="M6 7 H18 V9 H6 Z M6 12 H14 V14 H6 Z" />
              </svg>{" "}
              FabriChat
            </h2>
            <h4>Conversations</h4>
            {s.rooms.map((room) => (
              <button
                type="button"
                style="display:block;width:100%;text-align:left;padding:10px;border-radius:9px;border-width:0;background-color:#e1eaff"
                onClick={() => open({ key: room.key })}
              >
                {room.key === current ? "› " : ""}
                <Placement room={room} />
              </button>
            ))}
            <h4>Members · {roster.length}</h4>
            {roster.map((person) => <p>● {person.name}</p>)}
            {owner && !direct && (
              <details>
                <summary>Invite people</summary>
                {s.members.filter((p) => p.room !== current).map((person) => (
                  <button
                    type="button"
                    onClick={() =>
                      offerRoom({ person })}
                  >
                    Invite {person.name}
                  </button>
                ))}
              </details>
            )}
            {s.offers.filter((o) =>
              o.room === current && o.recipient === viewer
            )
              .map((offer) => (
                <button
                  type="button"
                  disabled={unavailable}
                  onClick={() => join({ offer, name })}
                >
                  Accept invitation
                </button>
              ))}
            <h4>Shared pieces</h4>
            {s.attachments.map((item) => (
              <div style="display:flex;align-items:center;gap:6px;margin-bottom:8px">
                {item}
                {item.title}
              </div>
            ))}
            <h4>Your profile</h4>
            <cf-input
              value={name}
              placeholder="Display name"
              aria-label="Display name"
              oncf-input={identify(s)}
            />
            {unavailable && (
              <p>Profile unavailable. Set a name to participate.</p>
            )}
          </nav>
          <section style="display:flex;flex-direction:column;min-width:0;flex-grow:1;padding:0 18px;gap:8px">
            {rooms.map((room) => (
              <h2 style="margin:4px">
                {room.place.kind === "group"
                  ? room.place.title
                  : room.place.kind === "direct"
                  ? room.place.peer
                  : room.place.container}
              </h2>
            ))}
            <div style="overflow:auto;flex-grow:1;padding:0 10px">
              {main.length > visible.length && s.count < 100 && (
                <button
                  type="button"
                  style="padding:5px 9px;border-radius:12px;border-width:0;background-color:#f1f5fa;color:#38527a;margin:2px"
                  onClick={() => more({ count: s.count })}
                >
                  Show earlier messages
                </button>
              )}
              {visible.map((m) => (
                <div>
                  <MessageRow
                    name={m.body?.name ?? ""}
                    stamp={m.stamp}
                    own={m.body?.author === viewer}
                    edited={m.edited}
                    live={m.status === "live"}
                    text={m.body?.text ?? ""}
                    quoted={m.quote === undefined
                      ? ""
                      : m.quote.status === "live"
                      ? m.quote.body?.text ?? ""
                      : "Message deleted"}
                  />
                  {m.status === "live" && m.card !== undefined && (
                    <div style="margin-left:48px;margin-top:8px">
                      {m.card.item !== undefined && (
                        <span>
                          {m.card.item}
                          <button
                            type="button"
                            onClick={() => pin({ message: m })}
                          >
                            Toggle pin · {m.card.title}
                          </button>
                          <small>Pin changes · {m.card.pinChanges}</small>
                        </span>
                      )}
                      <Preview card={m.card} />
                    </div>
                  )}
                  <div style="display:flex;flex-wrap:wrap;gap:5px;margin-left:48px;margin-top:5px">
                    {m.status === "live" && (
                      <div>
                        <button
                          type="button"
                          style={mine.get(m) ? selected : unselected}
                          disabled={unavailable}
                          onClick={() =>
                            toggle({ name, message: m, emoji: "👍" })}
                        >
                          👍 {likes.get(m) ?? 0}
                          {mine.get(m) ? " ✓" : ""}
                        </button>
                        <button
                          type="button"
                          style={loved.get(m) ? selected : unselected}
                          disabled={unavailable}
                          onClick={() =>
                            toggle({ name, message: m, emoji: "❤️" })}
                        >
                          ❤️ {hearts.get(m) ?? 0}
                          {loved.get(m) ? " ✓" : ""}
                        </button>
                        <button
                          type="button"
                          style="padding:5px 9px;border-radius:12px;border-width:0;background-color:#f1f5fa;color:#38527a;margin:2px"
                          onClick={() => act({ mode: "quote", target: m })}
                        >
                          Quote
                        </button>
                        {m.body?.author === viewer && (
                          <span>
                            <button
                              type="button"
                              style="padding:5px 9px;border-radius:12px;border-width:0;background-color:#f1f5fa;color:#38527a;margin:2px"
                              onClick={() => act({ mode: "edit", target: m })}
                            >
                              Edit
                            </button>

                            <button
                              type="button"
                              style="padding:5px 9px;border-radius:12px;border-width:0;background-color:#f1f5fa;color:#38527a;margin:2px"
                              disabled={unavailable}
                              onClick={() => act({ target: m, mode: "delete" })}
                            >
                              Delete
                            </button>
                          </span>
                        )}
                      </div>
                    )}
                    {m.status !== "obliterated" &&
                      (direct ? m.body?.author === viewer : owner) && (
                      <button
                        type="button"
                        style="padding:5px 9px;border-radius:12px;border-width:0;background-color:#f1f5fa;color:#38527a;margin:2px"
                        onClick={() => act({ target: m, mode: "strip" })}
                      >
                        Obliterate
                      </button>
                    )}
                    <button
                      type="button"
                      style="color:#2655b3;border-width:0;background-color:#f0f6ff;border-radius:10px"
                      onClick={() => focusThread({ target: m, close: false })}
                    >
                      {m.replies} {m.replies === 1 ? "reply" : "replies"}
                    </button>
                  </div>
                </div>
              ))}
            </div>
            <footer style="box-shadow:0 3px 14px #dae1f0;background-color:#f5f7fc;border-radius:13px;padding:12px">
              {s.pending !== undefined && (
                <div>
                  {s.strip ? "Remove message and byline?" : "Delete message?"}
                  {s.strip
                    ? (
                      <button
                        type="button"
                        onClick={() => remove({ confirm: true })}
                      >
                        Confirm removal
                      </button>
                    )
                    : (
                      <button
                        type="button"
                        onClick={() =>
                          post({
                            erase: true,
                            name,
                            text: "",
                            inThread: false,
                          })}
                      >
                        Confirm removal
                      </button>
                    )}
                  <button type="button" onClick={cancel(s)}>
                    Keep message
                  </button>
                </div>
              )}
              {quote !== undefined && (
                <div>
                  Replying to{" "}
                  {quote.body === undefined
                    ? "Message deleted"
                    : quote.body.text}{" "}
                  <button
                    type="button"
                    style="padding:5px 9px;border-radius:12px;border-width:0;background-color:#f1f5fa;color:#38527a;margin:2px"
                    onClick={cancel(s)}
                  >
                    Cancel quote
                  </button>
                </div>
              )}
              {s.editing !== undefined && (
                <button
                  type="button"
                  style="padding:5px 9px;border-radius:12px;border-width:0;background-color:#f1f5fa;color:#38527a;margin:2px"
                  onClick={cancel(s)}
                >
                  Cancel edit
                </button>
              )}
              {s.editing !== undefined && (
                <div>
                  Editing “{s.editing.body === undefined
                    ? ""
                    : s.editing.body.text}”
                </div>
              )}
              <cf-textarea
                aria-label="Message"
                placeholder="Write a message…"
                value={s.draft}
                oncf-input={input(s)}
              />
              <div style="display:flex;gap:6px;align-items:center">
                {/* The shared catalog keeps its occurrence IDs across room and editor changes. */}
                <details style="flex-grow:1">
                  <summary>＋ Attach a piece</summary>
                  {s.cards.map(
                    (card) => (
                      <button
                        type="button"
                        style="padding:5px 9px;border-radius:12px;border-width:0;background-color:#f1f5fa;color:#38527a;margin:2px"
                        disabled={s.editing !== undefined ||
                          card.room !== current}
                        onClick={() => pick({ card })}
                      >
                        {card.title}
                      </button>
                    ),
                  )}
                </details>
                {picked !== undefined && (
                  <button
                    type="button"
                    style="padding:5px 9px;border-radius:12px;border-width:0;background-color:#f1f5fa;color:#38527a;margin:2px"
                    onClick={detach(s)}
                  >
                    {picked.title} ×
                  </button>
                )}
                <button
                  type="button"
                  style="padding:6px;border-width:0;background-color:#f5f7fc;color:#38527a"
                  onClick={clear(s)}
                >
                  Clear
                </button>
                <button
                  type="button"
                  style="padding:9px 18px;background-color:var(--accent);cursor:pointer;color:white;border-radius:18px;border-width:0"
                  disabled={unavailable || s.pending !== undefined}
                  onClick={() =>
                    post({
                      erase: false,
                      name,
                      text: s.draft,
                      inThread: false,
                    })}
                >
                  {s.editing === undefined ? "Send" : "Save"}
                </button>
              </div>
            </footer>
          </section>
          {root !== undefined && (
            <aside style="width:300px;padding:14px;overflow:auto;background-color:#f9faff;border-radius:14px">
              <button
                type="button"
                onClick={() => focusThread({ target: root, close: true })}
              >
                Close thread
              </button>
              <h3>Thread</h3>
              {all.filter((m) => m === root || m.root === root).map((m) => (
                <div>
                  <MessageRow
                    name={m.body?.name ?? ""}
                    stamp={m.stamp}
                    own={m.body?.author === viewer}
                    edited={m.edited}
                    live={m.status === "live"}
                    text={m.body?.text ?? ""}
                    quoted={m.quote === undefined
                      ? ""
                      : m.quote.status === "live"
                      ? m.quote.body?.text ?? ""
                      : "Message deleted"}
                  />
                  {m.status === "live" && m.card !== undefined && (
                    <div style="margin-left:48px;margin-top:8px">
                      {m.card.item !== undefined && <span>{m.card.item}</span>}
                      <Preview card={m.card} />
                    </div>
                  )}
                </div>
              ))}
              <cf-textarea
                aria-label="Thread reply"
                value={s.replyDraft}
                oncf-input={keepReply(s)}
              />
              <button
                type="button"
                disabled={unavailable || s.editing !== undefined ||
                  s.pending !== undefined}
                onClick={() =>
                  post({
                    erase: false,
                    name,
                    text: s.replyDraft,
                    inThread: true,
                  })}
              >
                Reply in thread
              </button>
            </aside>
          )}
        </div>
      ),
    };
  },
);
