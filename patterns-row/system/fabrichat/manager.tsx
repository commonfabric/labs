// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Starts conversations through the shell and stores their returned addresses. */

import {
  type Default,
  handler,
  isReady,
  isRefused,
  isUnavailable,
  type Members,
  myRole,
  pattern,
  type PatternState,
  type PerUser,
  type Principal,
  principalOf,
  type RequiresOwner,
  type TrustedActionWrite,
  UI,
  type Verb,
  type Wish,
} from "@commonfabric/pattern-language";

import type { EditorSlot, LiveRoom } from "./adapter.tsx";

interface Conversation {
  address: string;
  title: string;
  peer?: Principal;
  deleted: boolean;
}

interface Proposal {
  title: string;
  direct: boolean;
  recipient?: Principal;
}

/** The source instance and lock IDs belong to the same installed room plan. */
interface Manager {
  editor?: EditorSlot;
  linked: Members<LiveRoom>;
  root: string;
  titleInput: number;
  directInput: number;
  offers: Wish<
    { did: string; instance: string; invitationId: string; note: string }[],
    "home",
    "activeOffers"
  >;
  profile?: Wish<{ principal: Principal; name: string }, "home", "chatProfile">;
  name: PerUser<Default<string, "">>;
  recipient?: PerUser<Principal>;
  prepared: PerUser<Default<boolean, false>>;
  proposals: PerUser<
    TrustedActionWrite<Default<Proposal[], []>, typeof prepare>
  >;
  rooms: PerUser<Default<Conversation[], []>>;
  selected?: PerUser<Conversation>;
}

type Start = { direct: boolean };
type Draft = Pick<
  Manager,
  "profile" | "name" | "recipient" | "proposals" | "prepared"
>;

/** Freezes the reviewed proposal before the shell starts a resumable run. */
const prepare: (s: Draft) => Verb<Start> = handler<RequiresOwner<Start>, Draft>(
  ({ direct }, s, { issuer }) => {
    if (s.prepared) throw new Error("Finish the pending room first.");
    const profile = s.profile;
    if (
      profile === undefined ||
      principalOf(profile.principal, "represents-principal") !== issuer ||
      profile.principal !== issuer || profile.name.trim() === ""
    ) throw new Error("Share a chat name from Home first.");
    const title = direct ? "Direct chat" : s.name.trim();
    const recipient = s.recipient;
    if (
      title === "" || recipient === issuer ||
      (direct && recipient === undefined)
    ) throw new Error("Choose a conversation name and recipient.");
    const old = s.proposals.at(0);
    if (old !== undefined) s.proposals.remove(old);
    s.proposals.push({ title, direct, recipient });
    s.prepared = true;
  },
);

const nameRoom = handler<{ detail: { value: string } }, Pick<Manager, "name">>(
  ({ detail }, s) => {
    s.name = detail.value;
  },
);
const choosePeer = handler<{ value: Principal }, Pick<Manager, "recipient">>(
  ({ value }, s, { issuer }) => {
    if (value === issuer) throw new Error("Choose someone else.");
    s.recipient = value;
  },
);

const clearRecipient = handler<void, Pick<Manager, "recipient">>((_, s) => {
  s.recipient = undefined;
});
const cancelStart = handler<void, Pick<Manager, "prepared">>((_, s) => {
  s.prepared = false;
});

interface Created {
  root: string;
  subjects: { role: string; subject: Principal }[];
}

/** A callback stores a navigation address. It confers no authority on the target. */
const created = handler<
  RequiresOwner<Created>,
  Pick<
    Manager,
    "proposals" | "rooms" | "selected" | "prepared" | "name" | "recipient"
  >
>((event, s) => {
  if (s.rooms.some((r) => r.address === event.root)) return;
  const proposal = s.proposals.at(0);
  if (
    !s.prepared || proposal === undefined || !event.root.startsWith("cf://") ||
    !event.root.endsWith("/~root")
  ) throw new Error("Expected a room address.");
  const peer = proposal.recipient;
  if (
    peer === undefined
      ? event.subjects.length !== 0
      : event.subjects.length !== 1 || event.subjects.at(0)?.subject !== peer ||
        event.subjects.at(0)?.role !== "writer"
  ) throw new Error("Invitation differs from the reviewed proposal.");
  s.rooms.push({
    address: event.root,
    title: proposal.title,
    peer: proposal.direct ? proposal.recipient : undefined,
    deleted: false,
  });
  s.selected = s.rooms.at(-1);
  s.name = "";
  s.recipient = undefined;
  s.prepared = false;
});
const selectRoom = handler<
  { room: Conversation },
  Pick<Manager, "rooms" | "selected">
>(({ room }, s) => {
  if (!s.rooms.includes(room) || room.deleted) {
    throw new Error("Chat unavailable.");
  }
  s.selected = room;
});

/** Only the room's trusted shell control can delete the space (CLIENT-93).
 * Removing a shortcut is personal and reversible, even after access ends.
 */
const moveShortcut = handler<
  { room: Conversation; deleted: boolean },
  Pick<Manager, "rooms" | "selected">
>(({ room, deleted }, s) => {
  if (!s.rooms.includes(room)) throw new Error("Chat unavailable.");
  room.deleted = deleted;
  if (deleted && s.selected === room) s.selected = undefined;
});

/** The shell route encodes the entire root address as one path component. */
function roomPath(address: string) {
  return "/row/" +
    address.replace(/%/g, "%25").replace(/:/g, "%3A").replace(/\//g, "%2F");
}

/** Personal room directory. Each creation uses the installed room's source. */
export const FabriChatManager = pattern(
  (s: PatternState<Manager>, { viewer }) => {
    const profile = s.profile;
    const ready = profile !== undefined && profile.principal === viewer &&
      principalOf(profile.principal, "represents-principal") === viewer &&
      profile.name.trim() !== "";
    const title = s.name;
    const peer = s.recipient;
    const proposal = s.prepared ? s.proposals.at(0) : undefined;
    const selected = s.selected;
    const move = moveShortcut(s);
    const start = prepare(s);
    const open = selectRoom(s);
    const owner = myRole() === "owner";
    return {
      moveShortcut: move,
      created: created(s),
      prepare: start,
      proposed: proposal?.title,
      rooms: s.rooms.map((r) => ({ address: r.address, title: r.title })),
      [UI]: owner
        ? (
          <div style="display:flex;gap:20px;min-height:420px;font-family:system-ui;color:#203049">
            <nav style="width:240px;background-color:#eef2fa;padding:16px;border-radius:14px">
              <h2>FabriChat</h2>
              <cf-principal value={viewer} />
              <h3>Conversations</h3>
              {s.rooms.filter((r) => !r.deleted).map((room) => (
                <div>
                  <button
                    type="button"
                    onClick={() => open({ room })}
                  >
                    {room.title}
                  </button>
                  {room.peer !== undefined && (
                    <cf-principal
                      value={room.peer}
                    />
                  )}
                </div>
              ))}
              {s.linked.map((room) =>
                isRefused(myRole(room)) || isUnavailable(room.title)
                  ? <p>Chat unavailable.</p>
                  : (
                    <details>
                      <summary>{room.title} · {myRole(room)}</summary>
                      {room}
                    </details>
                  )
              )}
              <h3>Offered</h3>
              {isReady(s.offers) &&
                s.offers.filter((offer) => offer.note.startsWith("cf://")).map((
                  offer,
                ) => <p>{offer.note} · Review in Home</p>)}
              <h3>Deleted from this list</h3>
              {s.rooms.filter((r) => r.deleted).map((room) => (
                <p>
                  {room.title}{" "}
                  <button
                    type="button"
                    onClick={() => move({ room, deleted: false })}
                  >
                    Restore
                  </button>
                </p>
              ))}
            </nav>
            <section>
              {selected !== undefined && (
                <div>
                  <h2>{selected.title}</h2>
                  <a href={roomPath(selected.address)}>Open conversation</a>
                  <p>{selected.address}</p>
                  <button
                    type="button"
                    onClick={() => move({ room: selected, deleted: true })}
                  >
                    Remove from list
                  </button>
                </div>
              )}
              {ready
                ? (
                  <div>
                    <h3>Start a chat</h3>
                    {proposal === undefined && (
                      <div>
                        {s.editor ? <s.editor label="New group" /> : (
                          <cf-input
                            aria-label="New group"
                            value={title}
                            oncf-input={nameRoom(s)}
                          />
                        )}
                        <p>Invite by DID</p>
                        <cf-principal-input oncf-change={choosePeer(s)} />
                        <p>Group · {title}</p>
                        <button
                          type="button"
                          discloses={[title]}
                          onClick={() => start({ direct: false })}
                        >
                          Prepare group
                        </button>
                        {peer !== undefined && (
                          <div>
                            <cf-principal value={peer} />
                            <button type="button" onClick={clearRecipient(s)}>
                              Remove recipient
                            </button>
                            Direct chat · {title}
                            <button
                              type="button"
                              discloses={[title]}
                              onClick={() => start({ direct: true })}
                            >
                              Prepare direct chat
                            </button>
                          </div>
                        )}
                      </div>
                    )}
                    {proposal !== undefined && (
                      <div>
                        <h4>{proposal.title}</h4>
                        <button type="button" onClick={cancelStart(s)}>
                          Discard proposal
                        </button>
                        {proposal.recipient !== undefined
                          ? (
                            <cf-space-act
                              act="create"
                              root={s.root}
                              verb="created"
                              bindings={[{
                                id: s.titleInput,
                                value: proposal.title,
                              }, {
                                id: s.directInput,
                                value: proposal.direct ? "direct" : "group",
                              }]}
                              subjects={[{
                                role: "writer",
                                subject: proposal.recipient,
                              }]}
                            />
                          )
                          : (
                            <cf-space-act
                              act="create"
                              root={s.root}
                              verb="created"
                              bindings={[{
                                id: s.titleInput,
                                value: proposal.title,
                              }]}
                            />
                          )}
                      </div>
                    )}
                  </div>
                )
                : (
                  <p>
                    Open Home → Profile → Share name in chats to start a
                    conversation.
                  </p>
                )}
            </section>
          </div>
        )
        : <p>Chat unavailable.</p>,
    };
  },
);
export default FabriChatManager;
