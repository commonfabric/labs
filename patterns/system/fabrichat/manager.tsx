// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Starts conversations through the shell and stores their returned addresses. */

import {
  type Default,
  handler,
  type InstanceRef,
  isReady,
  isRefused,
  isUnavailable,
  type Members,
  myRole,
  pattern,
  type PatternState,
  type PerUser,
  type Principal,
  type RequiresOwner,
  type TrustedActionWrite,
  UI,
  type Verb,
  type Wish,
} from "@commonfabric/pattern-language";

import type { EditorSlot, LiveRoom } from "./adapter.tsx";
import {
  displayName,
  type ProfileView,
  viewDisplayName,
} from "./profile-view.ts";
import {
  beginStart,
  type Conversation,
  created,
  moveShortcut,
  outcomes,
  type Proposal,
  selection,
  type Starts,
} from "./starts.ts";

/** The source instance and lock IDs belong to the same installed room plan. */
interface Manager extends Starts {
  editor?: EditorSlot;
  linked: Members<LiveRoom>;
  root: string;

  /** Number of the room's `firstTitle` input, which takes the typed name. */
  titleInput: number;
  directInput: number;
  offers: Wish<
    { did: string; instance: string; invitationId: string; note: string }[],
    "home",
    "activeOffers"
  >;
  profile?: Wish<InstanceRef<ProfileView>, "home", "profile">;
  prepared: PerUser<Default<boolean, false>>;
  proposals: PerUser<
    TrustedActionWrite<
      Default<Proposal[], []>,
      typeof prepare,
      "PrepareRoom",
      "FabriChatManager"
    >
  >;
}

type Start = { direct: boolean };
type Draft = Pick<
  Manager,
  | "profile"
  | "name"
  | "recipient"
  | "proposals"
  | "prepared"
  | "startSession"
  | "sessions"
  | "selected"
>;

/** Freezes the reviewed proposal before the shell starts a resumable run. */
const prepare: (s: Draft) => Verb<Start> = handler<RequiresOwner<Start>, Draft>(
  ({ direct }, s, { issuer }) => {
    if (s.prepared) throw new Error("Finish the pending room first.");
    if (displayName(s.profile, issuer) === "") {
      throw new Error("Set up a profile from Home first.");
    }
    const title = direct ? "Direct chat" : s.name.trim();
    const recipient = direct ? s.recipient : undefined;
    if (
      title === "" || recipient === issuer ||
      (direct && recipient === undefined)
    ) throw new Error("Name the group or choose a direct chat recipient.");
    // The shell can still finish a creation whose proposal was discarded.
    for (const old of s.proposals.slice(0, -15)) s.proposals.remove(old);
    const session = beginStart(s);
    s.proposals.push({ title, direct, recipient, session });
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

const selectRoom = handler<
  { room: Conversation },
  Pick<Manager, "rooms" | "selected">
>(({ room }, s) => {
  if (!s.rooms.includes(room) || room.deleted) {
    throw new Error("Chat unavailable.");
  }
  s.selected = room;
});

/** Personal room directory. Each creation uses the installed room's source. */
export const FabriChatManager = pattern(
  (s: PatternState<Manager>, { viewer }) => {
    const sender = viewDisplayName(s.profile, viewer);
    const ready = sender !== "";
    const title = s.name;
    const peer = s.recipient;
    const recipient = peer ?? viewer;
    const proposal = s.prepared ? s.proposals.at(-1) : undefined;
    const move = moveShortcut(s);
    const results = outcomes(s.requests, s.startSession);
    const selected = selection(s.rooms, s.selected, results.at(0));
    const start = prepare(s);
    const open = selectRoom(s);
    const owner = myRole() === "owner";
    return {
      moveShortcut: move,
      created: created(s),
      prepare: start,
      proposed: proposal?.title,
      requests: s.requests.map((r) => ({ root: r.root, at: r.at })),
      startOutcomes: results.map((r) => ({
        root: r.root,
        at: r.at,
      })),
      rooms: s.rooms.filter((r) => !r.deleted).map((r) => ({
        address: r.address,
        title: r.title,
      })),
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
                      <summary>
                        <a href={room}>{room.title}</a> · {myRole(room)}
                      </summary>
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
              {selected !== undefined && !selected.deleted && (
                <div>
                  <h2>{selected.title}</h2>
                  <a href={selected.target}>Open conversation</a>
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
                        <p>Group · {title}</p>
                        <button
                          type="button"
                          data-ui-pattern="FabriChatManager"
                          data-ui-event-integrity="FabriChatManager"
                          data-ui-action="PrepareRoom"
                          discloses={[title]}
                          onClick={() => start({ direct: false })}
                        >
                          Prepare group
                        </button>
                        <p>
                          Groups start with you alone. Add people in Members.
                        </p>
                        <h4>Direct chat</h4>
                        <p>Recipient DID</p>
                        <cf-principal-input oncf-change={choosePeer(s)} />
                        {peer !== undefined && (
                          <div>
                            <cf-principal value={recipient} />
                            <button type="button" onClick={clearRecipient(s)}>
                              Remove recipient
                            </button>
                            Direct chat as {sender}
                            <button
                              type="button"
                              data-ui-pattern="FabriChatManager"
                              data-ui-event-integrity="FabriChatManager"
                              data-ui-action="PrepareRoom"
                              discloses={[sender, recipient]}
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
                        {proposal.direct && proposal.recipient !== undefined &&
                          <cf-principal value={proposal.recipient} />}
                        <button type="button" onClick={cancelStart(s)}>
                          Discard proposal
                        </button>
                        {proposal.direct && proposal.recipient !== undefined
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
                                value: "direct",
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
                    Open Home → Profile to set up your profile and start a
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
