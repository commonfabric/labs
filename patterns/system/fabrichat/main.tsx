// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** FabriChat room manager, conversation and thread drawer. */

import {
  type BlobRef,
  type Default,
  handler,
  type Members,
  myRole,
  pattern,
  type PatternState,
  type PerUser,
  type Principal,
  type RequiresOwner,
  UI,
} from "@commonfabric/pattern-language";

import { FilePreview } from "../fabrifile/main.tsx";

import type { Attachment } from "./pieces.tsx";
import {
  bubble,
  type Card,
  type Change,
  type Chat,
  joinAsViewer,
  memberName,
  type Message,
  MessageRow,
  obliterate,
  type PendingFile,
  Preview,
  react,
  retitle,
  retitleThread,
  saveEdit,
  submit,
  viewDisplayName,
} from "./rows.tsx";

interface Invitation {
  role: string;
  subject: Principal;
}

interface Conversation extends Chat {
  attachments: Members<Attachment>;
  invitations: Default<Invitation[], []>;
  departed: PerUser<Default<boolean, false>>;
  deleted: Default<boolean, false>;
}

const granted = handler<
  RequiresOwner<{ role: string; subject: Principal }>,
  Pick<Conversation, "invitations" | "direct">
>((event, s) => {
  if (s.direct === "direct") {
    throw new Error("Direct chats have two participants.");
  }
  const old = s.invitations.find((r) => r.subject === event.subject);
  if (old !== undefined) old.role = event.role;
  else s.invitations.push({ role: event.role, subject: event.subject });
});

const revoked = handler<
  RequiresOwner<{ role: string; subject: Principal }>,
  Pick<Conversation, "invitations" | "members" | "current">
>((event, s) => {
  const old = s.invitations.find((r) => r.subject === event.subject);
  if (old !== undefined) s.invitations.remove(old);
  const participant = s.members.find((p) =>
    p.room === s.current && p.actor === event.subject
  );
  if (participant !== undefined) s.members.remove(participant);
});

const left = handler<
  void,
  Pick<Conversation, "departed" | "members" | "current">
>((_, s, { issuer }) => {
  const participant = s.members.find((p) =>
    p.room === s.current && p.actor === issuer
  );
  if (participant !== undefined) s.members.remove(participant);
  s.departed = true;
});
const deleted = handler<RequiresOwner<void>, Pick<Conversation, "deleted">>(
  (_, s) => {
    s.deleted = true;
  },
);

const attach = handler<
  { files: { file: BlobRef; name: string }[] },
  Pick<Chat, "uploads">
>(({ files }, s) => {
  if (files.length + s.uploads.length > 1) {
    throw new Error("Choose one file per message.");
  }
  for (const entry of files) {
    s.uploads.push({ name: entry.name, file: entry.file });
  }
});

const drop = handler<{ entry: PendingFile }, Pick<Chat, "uploads">>(
  ({ entry }, s) => {
    if (s.uploads.includes(entry)) s.uploads.remove(entry);
  },
);

/** Expands the current session’s timeline up to one hundred messages. */
export const earlier = handler<{ count: number }, Pick<Chat, "count">>(
  ({ count }, s) => {
    s.count = count === 30 ? 60 : count === 60 ? 90 : 100;
  },
);

const cancel = handler<void, Pick<Chat, "quote" | "editing" | "pending">>(
  (_, s) => {
    s.quote = undefined;
    s.editing = undefined;
    s.pending = undefined;
  },
);
/** Removes a pending attachment from the composer. */
export const detach = handler<void, Pick<Chat, "picked">>((_, s) => {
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

/** Picks a card from the current room. */
export const choose = handler<
  { card: Card },
  Pick<Chat, "current" | "cards" | "picked">
>(({ card }, s) => {
  if (!s.cards.includes(card) || card.room !== s.current) {
    throw new Error("Attachment unavailable.");
  }
  s.picked = card;
});

/** Replaces the main draft for this session. */
export const input = handler<Change, Pick<Chat, "draft">>(({ detail }, s) => {
  s.draft = detail.value;
});

/** Replaces the reply draft for this session. */
export const keepReply = handler<Change, Pick<Chat, "replyDraft">>(
  ({ detail }, s) => {
    s.replyDraft = detail.value;
  },
);

/** Discards only the main draft. */
export const clear = handler<void, Pick<Chat, "draft">>((_, s) => {
  s.draft = "";
});

/** Renders the conversation held by this space for its authenticated viewer. */
export const FabriChat = pattern(
  (s: PatternState<Conversation>, { viewer }) => {
    const name = viewDisplayName(s.profile, viewer);
    const unavailable = name === "";
    const removing = s.pending !== undefined;
    const editedMessage = s.editing;
    const editing = editedMessage !== undefined;
    const current = s.current;

    const all = s.messages.filter((m) => m.room === current);
    const main = s.messages.filter((m) =>
      m.room === current && m.root === undefined
    );
    const older = main.slice(-(s.count + 1), -s.count);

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
    const direct = s.direct === "direct";
    const role = myRole();
    const title = s.title;
    const owner = role === "owner";
    const discard = drop(s);
    const visible = main.slice(-s.count);
    const root = s.thread;
    const quote = s.quote;
    const picked = s.picked;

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

    const actionStyle: string =
      "padding:5px 9px;border-radius:12px;border-width:0;background-color:#f1f5fa;color:#38527a;margin:2px";
    const post = submit(s);
    const save = saveEdit(s);
    const remove = obliterate(s);

    const participants = s.members.filter((p) => p.room === current);
    const join = joinAsViewer(s);
    return {
      title: s.title,
      role,
      profileName: name,
      participants: participants.map((p) => ({
        actor: p.actor,
        name: memberName(p),
      })),
      joinAsViewer: join,
      invitations: s.invitations.length,
      retitle: retitle(s),
      retitleThread: retitleThread(s),
      granted: granted(s),
      revoked: revoked(s),
      left: left(s),
      deleted: deleted(s),
      obliterate: remove,
      submit: post,
      attach: attach(s),
      uploads: s.uploads.map((u) => ({ name: u.name, file: u.file })),
      messages: s.messages,
      reactions: s.reactions.length,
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
            <p>{title}</p>
            <h4>Participants · {participants.length}</h4>
            {participants.map((person) => (
              <p>
                ● {memberName(person)} <cf-principal value={person.actor} />
                {owner && !direct && person.actor !== viewer && (
                  <cf-space-act
                    act="revoke"
                    subject={person.actor}
                    verb="revoked"
                  />
                )}
              </p>
            ))}
            {!unavailable && (owner || role === "writer") &&
              !participants.some((p) => p.actor === viewer) && (
              <button type="button" onClick={join}>Join participants</button>
            )}
            {owner && !direct && <p>Manage access in Members.</p>}
            {owner
              ? <cf-space-act act="delete" verb="deleted" />
              : <cf-space-act act="leave" verb="left" />}
            <h4>Shared pieces</h4>
            {s.attachments.map((item) => (
              <div style="display:flex;align-items:center;gap:6px;margin-bottom:8px">
                {item}
                {item.title}
              </div>
            ))}
            <h4>Your profile</h4>
            <cf-principal value={viewer} />
            <p>
              {unavailable
                ? "Set a display name in your home profile to send messages."
                : name}
            </p>
            {unavailable && (
              <p>In Home, open Profile to create or select your profile.</p>
            )}
          </nav>
          <section style="display:flex;flex-direction:column;min-width:0;flex-grow:1;padding:0 18px;gap:8px">
            <h2 style="margin:4px">{title}</h2>
            {owner && !direct && (
              <div>
                Rename {title}{" "}
                <cf-input
                  aria-label="Rename group"
                  discloses={[title]}
                  oncf-submit={retitle(s)}
                />
              </div>
            )}
            <cf-vscroll flex showScrollbar snapToBottom>
              <div style="padding:0 10px">
                {s.count < 100 && older.map((_message) => (
                  <button
                    type="button"
                    style={actionStyle}
                    onClick={() => more({ count: s.count })}
                  >
                    Show earlier messages
                  </button>
                ))}
                {visible.map((m) => (
                  <div>
                    <MessageRow content={bubble(m, viewer)} />
                    {m.status === "live" && m.file !== undefined && (
                      <FilePreview name={m.file.name} file={m.file.file} />
                    )}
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
                          <small>{m.stamp}</small>
                          <button
                            type="button"
                            style={mine.get(m) ? selected : unselected}
                            disabled={unavailable}
                            discloses={[m.stamp]}
                            onClick={() => toggle({ message: m, emoji: "👍" })}
                          >
                            👍 {likes.get(m) ?? 0}
                            {mine.get(m) ? " ✓" : ""}
                          </button>
                          <button
                            type="button"
                            style={loved.get(m) ? selected : unselected}
                            disabled={unavailable}
                            discloses={[m.stamp]}
                            onClick={() => toggle({ message: m, emoji: "❤️" })}
                          >
                            ❤️ {hearts.get(m) ?? 0}
                            {loved.get(m) ? " ✓" : ""}
                          </button>
                          <button
                            type="button"
                            style={actionStyle}
                            onClick={() => act({ mode: "quote", target: m })}
                          >
                            Quote
                          </button>
                          {m.body?.author === viewer && (
                            <span>
                              <button
                                type="button"
                                style={actionStyle}
                                onClick={() => act({ mode: "edit", target: m })}
                              >
                                Edit
                              </button>

                              <button
                                type="button"
                                style={actionStyle}
                                disabled={unavailable}
                                onClick={() =>
                                  act({ target: m, mode: "delete" })}
                              >
                                Delete
                              </button>
                            </span>
                          )}
                        </div>
                      )}
                      {m.status !== "obliterated" &&
                        owner && (!direct || m.body?.author === viewer) && (
                        <button
                          type="button"
                          style={actionStyle}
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
            </cf-vscroll>
            <footer style="box-shadow:0 3px 14px #dae1f0;background-color:#f5f7fc;border-radius:13px;padding:12px">
              {removing && (
                <div>
                  Remove from {title}?
                  {s.strip
                    ? (
                      <button
                        type="button"
                        discloses={[title]}
                        onClick={() => remove({ confirm: true })}
                      >
                        Confirm removal · {title}
                      </button>
                    )
                    : (
                      <button
                        type="button"
                        discloses={[title]}
                        onClick={() => post({ erase: true, inThread: false })}
                      >
                        Confirm removal · {title}
                      </button>
                    )}
                  <button type="button" onClick={cancel(s)}>
                    Keep message
                  </button>
                </div>
              )}
              {quote !== undefined && (
                <div>
                  Replying to {quote.body?.text ?? "Message deleted"}{" "}
                  <button
                    type="button"
                    style={actionStyle}
                    onClick={cancel(s)}
                  >
                    Cancel quote
                  </button>
                </div>
              )}
              {editedMessage !== undefined && (
                <div>
                  <button
                    type="button"
                    style={actionStyle}
                    onClick={cancel(s)}
                  >
                    Cancel edit
                  </button>
                  Editing “{editedMessage.body?.text ?? ""}”
                </div>
              )}
              {!editing && s.uploads.length === 0 && (
                <div>
                  Attach a file <cf-file oncf-files={attach(s)} />
                </div>
              )}
              {s.uploads.map((entry) => (
                <div>
                  <FilePreview name={entry.name} file={entry.file} />
                  <button
                    type="button"
                    onClick={() => discard({ entry })}
                  >
                    Remove {entry.name}
                  </button>
                </div>
              ))}
              {editing &&
                all.filter((m) => m === editedMessage).map((m) => (
                  <div>
                    <p>Save changes in {title} · {m.stamp}</p>
                    <cf-textarea
                      aria-label="Message"
                      value={s.draft}
                      oncf-input={input(s)}
                      discloses={[title, m.stamp]}
                      oncf-submit={() => save({ message: m })}
                    />
                    <button
                      type="button"
                      style={actionStyle}
                      disabled={unavailable || removing}
                      discloses={[title, m.stamp]}
                      onClick={() => save({ message: m })}
                    >
                      Save
                    </button>
                  </div>
                ))}
              {!editing && (
                <div>
                  <p>Post in {title}</p>
                  <cf-textarea
                    aria-label="Message"
                    placeholder="Write a message…"
                    value={s.draft}
                    oncf-input={input(s)}
                    discloses={[title]}
                    oncf-submit={() => post({ erase: false, inThread: false })}
                  />
                  <div style="display:flex;gap:6px;align-items:center">
                    {/* The shared catalog keeps its occurrence IDs across room and editor changes. */}
                    <details style="flex-grow:1">
                      <summary>＋ Attach a piece</summary>
                      {s.cards.map(
                        (card) => (
                          <button
                            type="button"
                            style={actionStyle}
                            disabled={card.room !== current}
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
                        style={actionStyle}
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
                      style="padding:9px 18px;background-color:#315cc8;cursor:pointer;color:white;border-radius:18px;border-width:0"
                      disabled={unavailable || removing}
                      discloses={[title]}
                      onClick={() => post({ erase: false, inThread: false })}
                    >
                      Send
                    </button>
                  </div>
                </div>
              )}
            </footer>
          </section>
          {root !== undefined && (
            <aside style="width:300px;padding:14px;display:flex;flex-direction:column;gap:8px;background-color:#f9faff;border-radius:14px">
              <button
                type="button"
                onClick={() => focusThread({ target: root, close: true })}
              >
                Close thread
              </button>
              <h3>{root.threadTitle ?? "Thread"} · {title}</h3>
              <cf-input
                aria-label="Rename thread"
                discloses={[title]}
                oncf-submit={retitleThread(s)}
              />
              {all.filter((m) => m === root).map((_thread) => (
                <cf-vscroll flex showScrollbar snapToBottom>
                  <div>
                    {all.filter((m) =>
                      m === root
                    ).concat(
                      all.filter((m) =>
                        m.root === root
                      ).slice(-100),
                    ).map((m) => (
                      <div>
                        <MessageRow content={bubble(m, viewer)} />
                        {m.root !== undefined && m.status === "live" && (
                          <div>
                            {m.stamp}
                            <button
                              type="button"
                              discloses={[m.stamp]}
                              onClick={() =>
                                toggle({ message: m, emoji: "👍" })}
                            >
                              👍 {likes.get(m) ?? 0}
                            </button>
                            <button
                              type="button"
                              discloses={[m.stamp]}
                              onClick={() =>
                                toggle({ message: m, emoji: "❤️" })}
                            >
                              ❤️ {hearts.get(m) ?? 0}
                            </button>
                            {owner && (!direct || m.body?.author === viewer) &&
                              (
                                <button
                                  type="button"
                                  onClick={() =>
                                    act({ target: m, mode: "strip" })}
                                >
                                  Obliterate reply
                                </button>
                              )}
                          </div>
                        )}
                        {m.root !== undefined && m.status === "live" &&
                          m.body?.author === viewer && (
                          <div>
                            <button
                              type="button"
                              onClick={() => act({ mode: "edit", target: m })}
                            >
                              Edit reply
                            </button>
                            <button
                              type="button"
                              onClick={() => act({ mode: "delete", target: m })}
                            >
                              Delete reply
                            </button>
                          </div>
                        )}
                        {m.status === "live" && m.file !== undefined && (
                          <FilePreview name={m.file.name} file={m.file.file} />
                        )}
                        {m.status === "live" && m.card !== undefined && (
                          <div style="margin-left:48px;margin-top:8px">
                            {m.card.item !== undefined && (
                              <span>{m.card.item}</span>
                            )}
                            <Preview card={m.card} />
                          </div>
                        )}
                      </div>
                    ))}
                  </div>
                </cf-vscroll>
              ))}
              <cf-textarea
                aria-label="Thread reply"
                value={s.replyDraft}
                oncf-input={keepReply(s)}
                discloses={[title]}
                oncf-submit={() => post({ erase: false, inThread: true })}
              />
              <button
                type="button"
                disabled={unavailable || editing ||
                  removing}
                discloses={[title]}
                onClick={() => post({ erase: false, inThread: true })}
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
