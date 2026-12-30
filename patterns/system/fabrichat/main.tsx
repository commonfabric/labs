// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** FabriChat room manager, conversation and thread drawer. */

import {
  handler,
  isReady,
  isUnavailable,
  members,
  myRole,
  once,
  pattern,
  type PatternState,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

import { FilePreview } from "../fabrifile/main.tsx";
import {
  attach,
  createNote,
  drop,
  recordPins,
  requireCard,
  share,
  togglePiece,
  unshare,
} from "./catalog.tsx";
import {
  deleteRoom,
  inviteMember,
  leaveRoom,
  pickInvitee,
  removeAccess,
} from "./membership.ts";

import {
  bubble,
  cancel,
  type Card,
  type Change,
  type Chat,
  type Conversation,
  focus,
  joinAsViewer,
  memberName,
  type Message,
  MessageRow,
  obliterate,
  pieceTitle,
  Preview,
  quotedText,
  react,
  retitle,
  retitleThread,
  saveEdit,
  select,
  selection,
  sentAt,
  submit,
  viewDisplayName,
} from "./rows.tsx";

/** Expands the current session’s timeline up to one hundred messages. */
export const earlier = handler<{ count: number }, Pick<Chat, "count">>(
  ({ count }, s) => {
    s.count = count === 30 ? 60 : count === 60 ? 90 : 100;
  },
);

/** Picks a card from the current room. */
export const choose = handler<
  { card: Card },
  Pick<Chat, "current" | "cards" | "picked">
>(({ card }, s) => {
  requireCard(s, card);
  s.picked = card;
});

/** Removes a pending attachment from the composer. */
export const detach = handler<void, Pick<Chat, "picked">>((_, s) => {
  s.picked = undefined;
});

/** Replaces the main draft for this session. */
export const input = handler<Change, Pick<Chat, "draft">>(({ detail }, s) => {
  s.draft = detail.value;
});

/** Replaces the text of the message that is being edited. */
export const revise = handler<Change, Pick<Chat, "revision">>(
  ({ detail }, s) => {
    s.revision = detail.value;
  },
);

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
    const pending = s.pending;
    const removing = pending !== undefined;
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
    const title = s.title === "" ? s.firstTitle : s.title;
    const owner = role === "owner";
    const writer = owner || role === "writer";
    const discard = drop(s);
    const visible = main.slice(-s.count);
    const root = s.thread;
    const thread = all.filter((m) => m === root);
    const quote = s.quote;
    const quoted = quote === undefined ? "" : quotedText(quote);
    const picked = selection(s.picked);

    const more = earlier(s);
    const pick = choose(s);
    const pin = togglePiece(s);
    const record = recordPins(s);
    const library = s.library;
    const add = share(s);
    const withdraw = unshare(s);
    const cards = s.cards.filter((card) =>
      card.room === s.current && card.kind !== "removed"
    );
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
    const revoke = removeAccess(s);
    const admission = {
      act: "give",
      subject: s.invitee ?? viewer,
      role: "writer",
      space: "here",
    } as const;
    const deletion = {
      act: "delete",
      members: members().length,
      space: "here",
    } as const;
    const join = joinAsViewer(s);
    return {
      [TITLE]: title,
      title,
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
      obliterate: remove,
      submit: post,
      attach: attach(s),
      share: add,
      unshare: withdraw,
      cards,
      recordPins: record,
      // A forwarded call is the only change of its event. Copy the count
      // once the note has committed, even if several presses arrived together.
      pendingPins: s.cards.map((card) => {
        const count = card.kind === "piece" ? card.note?.pinChanges : undefined;
        return once(
          record,
          !isUnavailable(count) && count !== undefined &&
            count > card.pinChanges
            ? { card }
            : undefined,
          count ?? 0,
        ).pending;
      }),
      uploads: s.uploads.map((u) => ({ name: u.name, file: u.file })),
      messages: s.messages,
      quoted,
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
            {participants.map((person) => {
              const removal = {
                act: "take",
                subject: person.actor,
                space: "here",
              } as const;
              return (
                <p>
                  ● {memberName(person)} <cf-principal value={person.actor} />
                  {owner && !direct && person.actor !== viewer && (
                    <button
                      type="button"
                      data-ui-pattern="FabriChat"
                      data-ui-event-integrity="FabriChat"
                      data-ui-action="Remove"
                      discloses={[removal]}
                      onClick={() => revoke({ subject: removal.subject })}
                    >
                      <cf-access value={removal} />
                    </button>
                  )}
                </p>
              );
            })}
            {!unavailable && writer &&
              !participants.some((p) => p.actor === viewer) && (
              <button type="button" onClick={join}>Join participants</button>
            )}
            {owner && !direct && (
              <details>
                <summary>Invite a writer</summary>
                <cf-person-input
                  placeholder="Find a person"
                  allowAddress={false}
                  oncf-pick-principal={pickInvitee(s)}
                />
                {s.invitee !== undefined && (
                  <button
                    type="button"
                    data-ui-pattern="FabriChat"
                    data-ui-event-integrity="FabriChat"
                    data-ui-action="Invite"
                    discloses={[admission]}
                    onClick={inviteMember(s)}
                  >
                    <cf-access value={admission} />
                  </button>
                )}
              </details>
            )}
            {owner
              ? (
                <button
                  type="button"
                  data-ui-pattern="FabriChat"
                  data-ui-event-integrity="FabriChat"
                  data-ui-action="DeleteRoom"
                  discloses={[deletion]}
                  onClick={deleteRoom(s)}
                >
                  <cf-access value={deletion} />
                </button>
              )
              : <button type="button" onClick={leaveRoom(s)}>Leave</button>}
            <h4>Shared pieces</h4>
            {cards.length === 0 && <small>No pieces shared yet.</small>}
            {cards.map((card) => (
              <div>
                <Preview card={card} />
                <button
                  type="button"
                  style={actionStyle}
                  disabled={!writer}
                  onClick={() => withdraw({ card })}
                >
                  Remove · {pieceTitle(card)}
                </button>
              </div>
            ))}
            <details>
              <summary>Share a piece</summary>
              <small>Choose a saved piece in Home or create a note here.</small>
              {isReady(s.library) && library !== undefined &&
                !isUnavailable(library.title) && (
                <button
                  type="button"
                  disabled={!writer}
                  onClick={() => add({ item: library })}
                >
                  Share · {library.title}
                </button>
              )}
              <cf-input
                disabled={!writer}
                aria-label="New shared note"
                placeholder="New note · press Enter"
                oncf-submit={createNote(s)}
              />
            </details>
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
                  data-ui-pattern="FabriChat"
                  data-ui-event-integrity="FabriChat"
                  data-ui-action="RenameRoom"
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
                {visible.map((m) => {
                  const sent = sentAt(m);
                  const item = m.card?.item;
                  return (
                    <div>
                      <MessageRow content={bubble(m, viewer)} />
                      {m.status === "live" && m.file !== undefined && (
                        <FilePreview name={m.file.name} file={m.file.file} />
                      )}
                      {m.status === "live" && m.card !== undefined && (
                        <div style="margin-left:48px;margin-top:8px">
                          {item !== undefined && !isUnavailable(item.title) && (
                            <button
                              type="button"
                              onClick={() => item.toggle()}
                            >
                              Toggle pin · {pieceTitle(m.card)}
                            </button>
                          )}
                          {m.card.note !== undefined && (
                            <button
                              type="button"
                              onClick={() => pin({ message: m })}
                            >
                              Toggle pin · {pieceTitle(m.card)}
                            </button>
                          )}
                          <Preview card={m.card} />
                        </div>
                      )}
                      <div style="display:flex;flex-wrap:wrap;gap:5px;margin-left:48px;margin-top:5px">
                        {m.status === "live" && (
                          <div
                            data-ui-pattern="FabriChat"
                            data-ui-event-integrity="FabriChat"
                          >
                            <small>{sent}</small>
                            <button
                              type="button"
                              style={mine.get(m) ? selected : unselected}
                              disabled={unavailable}
                              data-ui-action="React"
                              discloses={[sent]}
                              onClick={() =>
                                toggle({ message: m, emoji: "👍" })}
                            >
                              👍 {likes.get(m) ?? 0}
                              {mine.get(m) ? " ✓" : ""}
                            </button>
                            <button
                              type="button"
                              style={loved.get(m) ? selected : unselected}
                              disabled={unavailable}
                              data-ui-action="React"
                              discloses={[sent]}
                              onClick={() =>
                                toggle({ message: m, emoji: "❤️" })}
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
                                  onClick={() =>
                                    act({ mode: "edit", target: m })}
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
                          onClick={() =>
                            focusThread({ target: m, close: false })}
                        >
                          {m.replies} {m.replies === 1 ? "reply" : "replies"}
                        </button>
                      </div>
                    </div>
                  );
                })}
              </div>
            </cf-vscroll>
            <footer style="box-shadow:0 3px 14px #dae1f0;background-color:#f5f7fc;border-radius:13px;padding:12px">
              <span
                role="status"
                aria-label="Sending message"
                data-pending-output={current}
                style="display:block;color:#315cc8;white-space:pre-wrap;overflow:auto;max-height:6em"
              />
              {all.filter((m) => m === pending).map((m) => {
                const sent = sentAt(m);
                const body = m.status === "live"
                  ? m.body?.text ?? ""
                  : "Message deleted";
                return (
                  <div>
                    {s.strip
                      ? (
                        <div>
                          Remove “{body}” and its author details from {title} ·
                          {" "}
                          {sent}?
                          <button
                            type="button"
                            data-ui-pattern="FabriChat"
                            data-ui-event-integrity="FabriChat"
                            data-ui-action="Obliterate"
                            discloses={[title, sent, body]}
                            onClick={() => remove({ confirm: true })}
                          >
                            Remove message and author details
                          </button>
                        </div>
                      )
                      : (
                        <div>
                          Delete “{body}” from {title} · {sent}{" "}
                          and keep the author’s name?
                          <button
                            type="button"
                            data-ui-pattern="FabriChat"
                            data-ui-event-integrity="FabriChat"
                            data-ui-action="Delete"
                            discloses={[title, sent, body]}
                            onClick={() =>
                              post({ erase: true, inThread: false })}
                          >
                            Delete message and keep author name
                          </button>
                        </div>
                      )}
                    <button type="button" onClick={cancel(s)}>
                      Keep message
                    </button>
                  </div>
                );
              })}
              {quote !== undefined && (
                <div>
                  Replying to {quoted}{" "}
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
                all.filter((m) => m === editedMessage).map((m) => {
                  const sent = sentAt(m);
                  return (
                    <div
                      data-ui-pattern="FabriChat"
                      data-ui-event-integrity="FabriChat"
                    >
                      <p>Save changes in {title} · {sent}</p>
                      <cf-textarea
                        aria-label="Message"
                        value={s.revision ?? m.body?.text ?? ""}
                        oncf-input={revise(s)}
                        data-ui-action="Edit"
                        discloses={[title, sent]}
                        oncf-submit={() => save({ message: m })}
                      />
                      <button
                        type="button"
                        style={actionStyle}
                        disabled={unavailable || removing}
                        data-ui-action="Edit"
                        discloses={[title, sent]}
                        onClick={() => save({ message: m })}
                      >
                        Save
                      </button>
                    </div>
                  );
                })}
              {!editing && (
                <div>
                  <p>Post in {title}</p>
                  <cf-textarea
                    aria-label="Message"
                    placeholder="Write a message…"
                    value={s.draft}
                    oncf-input={input(s)}
                    data-ui-pattern="FabriChat"
                    data-ui-event-integrity="FabriChat"
                    data-ui-action="Post"
                    discloses={[title]}
                    data-pending-group={current}
                    data-pending-text={s.draft}
                    oncf-submit={() => post({ erase: false, inThread: false })}
                  />
                  <div style="display:flex;gap:6px;align-items:center">
                    {/* The shared catalog keeps its occurrence IDs across room and editor changes. */}
                    <details style="flex-grow:1">
                      <summary>＋ Attach a piece</summary>
                      {cards.length === 0 && (
                        <small>Share a piece in the sidebar first.</small>
                      )}
                      {cards.map(
                        (card) => (
                          <button
                            type="button"
                            style={actionStyle}
                            disabled={!writer}
                            onClick={() => pick({ card })}
                          >
                            {pieceTitle(card)}
                          </button>
                        ),
                      )}
                    </details>
                    {picked !== undefined && (
                      <button
                        type="button"
                        style={actionStyle}
                        disabled={!writer}
                        onClick={detach(s)}
                      >
                        {pieceTitle(picked)} ×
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
                      data-ui-pattern="FabriChat"
                      data-ui-event-integrity="FabriChat"
                      data-ui-action="Post"
                      discloses={[title]}
                      data-pending-group={current}
                      data-pending-text={s.draft}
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
            <aside style="width:300px;padding:14px;overflow:auto;background-color:#f9faff;border-radius:14px">
              <button
                type="button"
                onClick={() => focusThread({ target: root, close: true })}
              >
                Close thread
              </button>
              {thread.map((target) => (
                <div
                  data-ui-pattern="FabriChat"
                  data-ui-event-integrity="FabriChat"
                >
                  <h3>{target.threadTitle ?? "Thread"} · {title}</h3>
                  <cf-input
                    aria-label="Rename thread"
                    data-ui-action="RenameThread"
                    discloses={[title]}
                    oncf-submit={retitleThread(s)}
                  />
                </div>
              ))}
              {thread.map((_thread) => (
                <cf-vscroll flex showScrollbar snapToBottom>
                  <div>
                    {all.filter((m) =>
                      m === root
                    ).concat(
                      all.filter((m) =>
                        m.root === root
                      ).slice(-100),
                    ).map((m) => {
                      const sent = sentAt(m);
                      return (
                        <div>
                          <MessageRow content={bubble(m, viewer)} />
                          {m.root !== undefined && m.status === "live" && (
                            <div
                              data-ui-pattern="FabriChat"
                              data-ui-event-integrity="FabriChat"
                            >
                              {sent}
                              <button
                                type="button"
                                data-ui-action="React"
                                discloses={[sent]}
                                onClick={() =>
                                  toggle({ message: m, emoji: "👍" })}
                              >
                                👍 {likes.get(m) ?? 0}
                              </button>
                              <button
                                type="button"
                                data-ui-action="React"
                                discloses={[sent]}
                                onClick={() =>
                                  toggle({ message: m, emoji: "❤️" })}
                              >
                                ❤️ {hearts.get(m) ?? 0}
                              </button>
                              {owner &&
                                (!direct || m.body?.author === viewer) &&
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
                                onClick={() =>
                                  act({ mode: "delete", target: m })}
                              >
                                Delete reply
                              </button>
                            </div>
                          )}
                          {m.status === "live" && m.file !== undefined && (
                            <FilePreview
                              name={m.file.name}
                              file={m.file.file}
                            />
                          )}
                          {m.status === "live" && m.card !== undefined && (
                            <div style="margin-left:48px;margin-top:8px">
                              <Preview card={m.card} />
                            </div>
                          )}
                        </div>
                      );
                    })}
                  </div>
                </cf-vscroll>
              ))}
              {thread.map((target) => (
                <div
                  data-ui-pattern="FabriChat"
                  data-ui-event-integrity="FabriChat"
                >
                  Reply to {target.body?.text ?? "Message deleted"} · {title}
                  <cf-textarea
                    aria-label="Thread reply"
                    value={s.replyDraft}
                    oncf-input={keepReply(s)}
                    data-ui-action="Post"
                    discloses={[title]}
                    oncf-submit={() => post({ erase: false, inThread: true })}
                  />
                  <button
                    type="button"
                    disabled={unavailable || editing ||
                      removing}
                    data-ui-action="Post"
                    discloses={[title]}
                    onClick={() => post({ erase: false, inThread: true })}
                  >
                    Reply in thread
                  </button>
                </div>
              ))}
            </aside>
          )}
        </div>
      ),
    };
  },
);
