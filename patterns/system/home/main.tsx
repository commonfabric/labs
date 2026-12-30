// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** A private, single-owner Home over compiled rows. */

import {
  isUnavailable,
  pattern,
  type PatternState,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

import {
  ask,
  dismiss,
  dismissAsker,
  homeTitle,
  pendingQuestion,
  pruneQuestions,
  type Questions,
  questionsView,
  questionTitle,
  withdraw,
} from "./asks.tsx";
import {
  forgetPiece,
  savePiece,
  selectPiece,
  setResources,
} from "./saved-pieces.ts";
import {
  agentRuns,
  InboxNotice,
  NoteCard,
  SpaceDetails,
  TaskCard,
} from "./cards.tsx";
import {
  acceptOffer,
  acknowledgeSpaceAct,
  addFavorite,
  addJournalEntry,
  addProfile,
  addSpace,
  adoptSpace,
  announceAgent,
  changeMembership,
  chooseProfile,
  createPiece,
  editQuery,
  editSpaceLabel,
  editTag,
  editTagDraft,
  editThought,
  editTitle,
  filterKind,
  filterMembership,
  type HomeInput as DirectoryInput,
  join,
  leave,
  matches,
  openSpace,
  pin,
  profileLabel,
  profileNames,
  recordPersona,
  recordSpace,
  registerSharedSpace,
  removeFavorite,
  removeMembership,
  removePersona,
  removeSharedSpace,
  removeSpace,
  renameSpace,
  retitleSharedSpace,
  selectTab,
  setRetired,
  setUrl,
  startSpaceAct,
  toggleTask,
  updatePersonaReadsFor,
} from "./model.ts";
import {
  blockSender,
  dismissOffer,
  listedOffers,
  type Offer,
  offer,
  pruneOffers,
  unblockSender,
} from "./inbox.ts";

interface HomeInput extends DirectoryInput, Questions {}

/** The owner sees the manager. Other viewers receive only an unavailable message. */
export const Home = pattern((state: PatternState<HomeInput>, { viewer }) => {
  const isOwner = viewer === state.owner;
  const dismissOne = dismiss(state);
  const dismissAll = dismissAsker(state);
  const pending = state.questions.filter((row) =>
    pendingQuestion(row, state.withdrawals)
  );
  const newest = pending.slice(-20).toReversed();
  const choose = selectTab(state);
  const add = addSpace(state);
  const open = openSpace(state);
  const create = createPiece(state);
  const save = addFavorite(state);
  const toggle = toggleTask(state);
  const unfavorite = removeFavorite(state);
  const promote = pin(state);
  const tag = editTag(state);
  const archive = changeMembership(state);
  const status = filterMembership(state);
  const kind = filterKind(state);
  const selectForSharing = selectPiece(state);
  const selected = isOwner
    ? state.selectedPiece ?? state.savedPieces.at(0)
    : undefined;
  const forget = forgetPiece(state);
  const registerProfile = addProfile(state);
  const selectProfile = chooseProfile(state);
  const retire = setRetired(state);
  const record = addJournalEntry(state);
  const drop = removeSpace(state);
  const updateUrl = setUrl(state);
  const kinds = [
    { id: "", label: "All types" },
    { id: "loom", label: "Looms" },
    { id: "chat", label: "Chats" },
  ];
  const memberships = [
    { id: "saved", label: "Saved" },
    { id: "archived", label: "Archived" },
    { id: "deleted", label: "Deleted" },
    { id: "other", label: "Other states" },
  ];
  // Only the owner may read the rows of a private list, so every output asks
  // who reads before it reads one.
  const listed = isOwner
    ? new Set(listedOffers(state.offers, state.choices, state.blocked))
    : new Set<Offer>();
  const activeOffers = isOwner
    ? state.offers.filter((row) => listed.has(row))
    : [];
  const chosen = state.defaultProfile !== undefined &&
      !state.defaultProfile.retired &&
      state.profiles.includes(state.defaultProfile)
    ? state.defaultProfile
    : state.profiles.find((row) => !row.retired);
  return {
    [TITLE]: isOwner ? homeTitle(pending) : undefined,
    ask: ask(state),
    withdraw: withdraw(state),
    pruneQuestions: pruneQuestions(state),
    asks: isOwner ? questionsView(pending) : [],
    resources: isOwner ? state.resources : undefined,
    setResources: setResources(state),
    profile: isOwner ? chosen?.target : undefined,
    profileNames: profileNames(
      state.profiles.filter((entry) => isOwner && !entry.retired),
      chosen,
    ),
    profiles: state.profiles.filter(() => isOwner).map((
      row,
    ) => ({
      target: row.target,
      address: row.address,
      retired: row.retired,
      isDefault: row === chosen,
    })),
    shareablePiece: selected?.item,
    selectPiece: selectForSharing,
    savePiece: savePiece(state),
    forgetPiece: forget,
    addProfile: registerProfile,
    chooseProfile: selectProfile,
    setRetired: retire,
    personas: isOwner
      ? state.personas.map((row) => ({
        principal: row.principal,
        control: row.control,
        readsFor: row.readsFor,
        profileAddress: row.profileAddress,
        label: row.label,
      }))
      : [],
    recordPersona: recordPersona(state),
    updatePersonaReadsFor: updatePersonaReadsFor(state),
    removePersona: removePersona(state),
    spaces: isOwner
      ? state.spaces.filter((row) => row.membershipId !== "").map((row) => ({
        did: row.did,
        membershipId: row.membershipId,
        name: row.name,
        role: row.role,
      }))
      : [],
    announceAgent: announceAgent(state),
    // Keep the private view and its relation together across a server rollback.
    agentNotices: isOwner
      ? state.agentNotices.map(
        (r) => ({ queue: r.queue, requestId: r.requestId, space: r.space }),
      )
      : [],
    // Ended requests stay here until their requester removes them.
    agentRuns: isOwner ? agentRuns(state.runs) : [],
    startSpaceAct: startSpaceAct(state),
    acknowledgeSpaceAct: acknowledgeSpaceAct(state),
    pendingSpaceActs: isOwner
      ? state.spaceActs.filter((row) => !row.complete)
        .map((row) => ({ runId: row.runId, proposal: row.proposal }))
      : [],
    spaceActReceipts: isOwner
      ? state.receipts.map((row) => ({ runId: row.runId, step: row.step }))
      : [],
    pendingRuns: isOwner
      ? state.protocolRuns.filter((row) => !row.complete).map((row) => ({
        run: row,
        kind: row.kind,
        did: row.did,
        instance: row.instance,
        invitationId: row.invitationId,
        membershipId: row.membershipId,
        needsSecret: row.needsSecret,
      }))
      : [],
    activeOffers: activeOffers.map((row) => ({
      delivery: row,
      did: row.did,
      fromName: row.fromName,
      fromPrincipal: row.fromPrincipal,
      id: row.id,
      instance: row.instance,
      invitationId: row.invitationId,
      note: row.note,
      title: row.title,
    })),
    blockedSenders: isOwner
      ? state.blocked.map((row) => ({ who: row.who }))
      : [],
    acceptOffer: acceptOffer(state),
    dismissOffer: dismissOffer(state),
    blockSender: blockSender(state),
    unblockSender: unblockSender(state),
    pruneOffers: pruneOffers(state),
    join: join(state),
    leave: leave(state),
    offer: offer(state),
    recordSpace: recordSpace(state),
    removeMembership: removeMembership(state),
    registerSharedSpace: registerSharedSpace(state),
    changeSharedSpaceMembership: archive,
    retitleSharedSpace: retitleSharedSpace(state),
    removeSharedSpace: removeSharedSpace(state),
    renameSpace: renameSpace(state),
    adoptSpace: adoptSpace(state),
    // A list view opens only in the selected branch. Keep private counts
    // and searches there so the visitor's root query reads only the owner.
    [UI]: isOwner
      ? (
        <div style="font-family:system-ui,sans-serif;color:#172f35;line-height:1.5;padding:12px">
          <section style="--home-accent:#17574f;--home-line:#dae6e4;--home-ink:#173f3b;max-width:900px;margin:0 auto 24px;background-color:white;color:var(--home-ink);border:1px solid var(--home-line);border-radius:18px;box-shadow:0 8px 32px #15393814;overflow-wrap:anywhere">
            <header style="display:flex;flex-wrap:wrap;align-items:center;gap:12px;padding:20px 24px 12px">
              <svg
                width="36"
                height="36"
                viewBox="0 0 36 36"
              >
                <rect width="36" height="36" rx="11" fill="#17574f" />
                <path
                  d="M7 17 L18 7 L29 17 L26 17 L26 28 L21 28 L21 19 L15 19 L15 28 L10 28 L10 17 Z"
                  fill="#cff7d6"
                />
              </svg>
              <h1 style="font-weight:400;letter-spacing:-1px;margin:0;font-size:26px;flex-grow:1">
                home<strong>space</strong>
              </h1>
              <cf-badge style="background-color:#eef8f5;color:#17574f;font-weight:600">
                {state.directory.length === 0 && <span>My home</span>}
                {state.directory.slice(0, 1).map((home) => (
                  <span>{home.label}</span>
                ))}
              </cf-badge>
            </header>
            {pending.length > 0 && (
              <section aria-label="Questions" style="padding:0 24px 18px">
                <h2 aria-label="Pending questions" role="heading">
                  Questions ({pending.length})
                </h2>
                {newest.map((row) => {
                  const title = questionTitle(row);
                  const first = newest.find((other) =>
                    other.asker === row.asker
                  ) === row;
                  return (
                    <article style="padding:14px 0;border-top:1px solid #dae6e4">
                      <cf-author
                        role="note"
                        aria-label="Asked by"
                        $value={row.why}
                      />{" "}
                      asks
                      <p
                        role="note"
                        aria-label="Reason"
                        style="white-space:pre-wrap"
                      >
                        {row.why}
                      </p>
                      <cf-hstack gap="3" wrap>
                        <strong>{title}</strong>
                        <a href={row.shows}>Open to decide</a>
                        <button
                          type="button"
                          onClick={() =>
                            dismissOne({ question: row })}
                        >
                          Dismiss
                        </button>
                        {first && (
                          <button
                            type="button"
                            onClick={() => dismissAll({ question: row })}
                          >
                            Dismiss all from this asker
                          </button>
                        )}
                      </cf-hstack>
                    </article>
                  );
                })}
              </section>
            )}
            {state.refusals.map((entry) => <InboxNotice entry={entry} />)}
            <cf-tabs value="spaces" style="display:block">
              <cf-tab-list
                aria-label="Home"
                style="display:flex;gap:4px;flex-wrap:wrap;padding:0 18px 14px;border-bottom:1px solid #dae6e4"
              >
                <cf-tab
                  role="tab"
                  value="spaces"
                  onClick={() => choose({ tab: "spaces" })}
                >
                  Spaces
                </cf-tab>
                <cf-tab
                  role="tab"
                  value="favorites"
                  onClick={() => choose({ tab: "favorites" })}
                >
                  Favorites
                </cf-tab>
                <cf-tab
                  role="tab"
                  value="profile"
                  onClick={() => choose({ tab: "profile" })}
                >
                  Profile
                </cf-tab>
                <cf-tab
                  role="tab"
                  value="self"
                  onClick={() => choose({ tab: "self" })}
                >
                  Self
                </cf-tab>
                <cf-tab
                  role="tab"
                  value="agent-runs"
                  onClick={() => choose({ tab: "agent-runs" })}
                >
                  Agent runs
                </cf-tab>
                <cf-tab
                  role="tab"
                  value="chats"
                  onClick={() => choose({ tab: "chats" })}
                >
                  Chats
                </cf-tab>
                <cf-tab
                  role="tab"
                  value="social-spaces"
                  onClick={() => choose({ tab: "social-spaces" })}
                >
                  Social spaces
                </cf-tab>
              </cf-tab-list>
              <cf-tab-panel value="spaces">
                {state.tab === "spaces" && (
                  <section style="display:flex;flex-direction:column;gap:14px;padding:20px 24px">
                    <h2 style="margin:0;font-size:19px">My Spaces</h2>
                    {activeOffers.map((item) => (
                      <p>
                        Invitation ·{" "}
                        {item.title === "" ? "" : item.title + " · "}
                        {item.note === "" ? "" : item.note + " · "}
                        {item.did}
                        {" · from "}
                        {item.fromName === "" ? "" : item.fromName + " "}
                        <cf-principal value={item.fromPrincipal} />
                      </p>
                    ))}
                    {state.spaces.length === 0 && (
                      <p style="color:#536969;font-style:italic;text-align:center">
                        No spaces yet. Create one below.
                      </p>
                    )}
                    {state.spaces.map((space) => (
                      <div style="display:flex;align-items:center;gap:10px;padding:8px 12px;border:1px solid #dae6e4;border-radius:12px">
                        <svg
                          width="22"
                          height="22"
                          viewBox="0 0 24 24"
                        >
                          <path
                            d="M2 5 H10 L12 7 H22 V20 H2 Z"
                            fill="#abe2cb"
                            stroke="#236156"
                          />
                        </svg>
                        {space.did === ""
                          ? (
                            <span style="flex-grow:1">
                              {space.name} · Local label
                            </span>
                          )
                          : (
                            <button
                              type="button"
                              style="cursor:pointer;font-family:inherit;font-weight:600;background-color:white;border:0;color:#17574f;flex-grow:1;text-align:left;font-size:14px;padding:6px 0"
                              onClick={() => open({ did: space.did })}
                            >
                              {space.name === "" ? space.did : space.name}
                            </button>
                          )}
                        {space.membershipId !== ""
                          ? <span>{space.role}</span>
                          : (
                            <button
                              type="button"
                              style="cursor:pointer;font-family:inherit;background-color:white;border:0;color:#606068;padding:6px 10px"
                              aria-label="Remove space"
                              onClick={() => drop({ space })}
                            >
                              ✕
                            </button>
                          )}
                      </div>
                    ))}
                    {state.selected !== "" && state.spaces.some((row) =>
                      row.did === state.selected
                    ) && (
                      <div style="background-color:#f2f7f6;padding:16px;border-radius:14px">
                        <h3 style="margin:0 0 8px">Pieces</h3>
                        {!state.pieces.some((row) =>
                          row.did === state.selected
                        ) && <p>No pieces yet.</p>}
                        {state.pieces.filter((row) =>
                          row.did === state.selected
                        )
                          .map(
                            (piece) => (
                              <cf-card style="background-color:white;margin-bottom:10px;border:1px solid #deebe7;box-shadow:0 2px 5px #173f3b08">
                                {piece.task
                                  ? <TaskCard piece={piece} />
                                  : <NoteCard piece={piece} />}
                                {piece.task && (
                                  <button
                                    type="button"
                                    style="cursor:pointer;font-family:inherit;font-size:13px;font-weight:600;color:#16594f;background-color:#eef8f5;border:1px solid #c8e6dd;border-radius:8px;padding:7px 12px;margin:4px"
                                    onClick={() => toggle({ piece })}
                                  >
                                    {piece.done ? "Reopen" : "Complete"}
                                  </button>
                                )}
                                <button
                                  type="button"
                                  style="cursor:pointer;font-family:inherit;font-size:13px;font-weight:600;color:#16594f;background-color:#eef8f5;border:1px solid #c8e6dd;border-radius:8px;padding:7px 12px;margin:4px"
                                  onClick={() => save({ piece })}
                                >
                                  <svg
                                    width="14"
                                    height="14"
                                    viewBox="0 0 24 24"
                                  >
                                    <path
                                      d="M12 2 L15 9 L22 9 L17 14 L19 22 L12 18 L5 22 L7 14 L2 9 L9 9 Z"
                                      fill="#fff"
                                      stroke="#17574f"
                                    />
                                  </svg>{" "}
                                  Favorite
                                </button>
                              </cf-card>
                            ),
                          )}
                        <cf-input
                          aria-label="Piece title"
                          value={state.title}
                          placeholder="Piece title"
                          oncf-input={editTitle(state)}
                        />
                        <button
                          type="button"
                          style="cursor:pointer;font-family:inherit;font-size:13px;font-weight:600;color:#16594f;background-color:#eef8f5;border:1px solid #c8e6dd;border-radius:8px;padding:7px 12px;margin:4px"
                          onClick={() =>
                            create({
                              did: state.selected,
                              title: state.title,
                              task: false,
                            })}
                        >
                          New note
                        </button>
                        <button
                          type="button"
                          style="cursor:pointer;font-family:inherit;font-size:13px;font-weight:600;color:#16594f;background-color:#eef8f5;border:1px solid #c8e6dd;border-radius:8px;padding:7px 12px;margin:4px"
                          onClick={() =>
                            create({
                              did: state.selected,
                              title: state.title,
                              task: true,
                            })}
                        >
                          New task
                        </button>
                        <button
                          type="button"
                          style="cursor:pointer;font-family:inherit;font-size:13px;font-weight:600;color:#16594f;background-color:#eef8f5;border:1px solid #c8e6dd;border-radius:8px;padding:7px 12px;margin:4px"
                          onClick={() => open({ did: "" })}
                        >
                          Close
                        </button>
                      </div>
                    )}
                    <section>
                      <h3>Pieces for sharing</h3>
                      {state.savedPieces.length === 0 && (
                        <p>No pieces saved for sharing.</p>
                      )}
                      {state.savedPieces.map((piece) => {
                        const title = isUnavailable(piece.item.title)
                          ? "Unavailable piece"
                          : piece.item.title;
                        return (
                          <div>
                            {piece === selected
                              ? <strong>Ready to share · {title}</strong>
                              : (
                                <button
                                  type="button"
                                  onClick={() => selectForSharing({ piece })}
                                >
                                  Choose · {title}
                                </button>
                              )}{" "}
                            <button
                              type="button"
                              onClick={() => forget({ piece })}
                            >
                              Forget · {title}
                            </button>
                          </div>
                        );
                      })}
                    </section>
                    <div style="display:flex;flex-direction:column;gap:6px;border-top:1px solid #dae6e4;padding-top:16px">
                      <h3 style="margin:0;font-size:14px">Create Space</h3>
                      <cf-input
                        aria-label="Space label"
                        placeholder="Space label..."
                        value={state.spaceLabel}
                        oncf-input={editSpaceLabel(state)}
                        oncf-submit={() =>
                          add({ did: "", name: state.spaceLabel })}
                      />
                      <p style="font-size:12px;color:#54686a;margin:0">
                        Press Enter to add a local label. Creating a space
                        requires the host.
                      </p>
                    </div>
                    <div style="display:flex;flex-direction:column;gap:6px;border-top:1px solid #dae6e4;padding-top:16px">
                      <h3 style="margin:0;font-size:14px">Settings</h3>
                      <label style="font-size:13px;color:#666">
                        Default App Pattern URL
                      </label>
                      <cf-input
                        aria-label="Default App Pattern URL"
                        value={state.defaultAppUrl}
                        placeholder="/api/patterns/system/default-app/default-app.tsx"
                        oncf-input={updateUrl}
                      />
                      <span style="font-size:12px;color:#54686a;margin:0">
                        Pattern URL for new spaces. Leave empty for system
                        default.
                      </span>
                    </div>
                  </section>
                )}
              </cf-tab-panel>
              <cf-tab-panel value="favorites">
                {state.tab === "favorites" && (
                  <section style="padding:20px 24px">
                    <h2 style="font-size:19px;margin:0 0 12px">Favorites</h2>
                    <cf-input
                      aria-label="Tag"
                      placeholder="Tag"
                      value={state.tag}
                      oncf-input={editTagDraft(state)}
                    />
                    {state.favorites.toSorted((a, b) => a.order - b.order)
                      .map(
                        (favorite) => (
                          <article style="padding:12px;border:1px solid #dae6e4;border-radius:10px;margin-top:8px">
                            <strong>{favorite.piece.title}</strong>{" "}
                            <span style="color:#666">{favorite.tag}</span>
                            <p style="margin:6px 0">
                              {favorite.piece.summary}
                            </p>
                            <button
                              type="button"
                              style="cursor:pointer;font-family:inherit;font-size:13px;font-weight:600;color:#16594f;background-color:#eef8f5;border:1px solid #c8e6dd;border-radius:8px;padding:7px 12px;margin:4px"
                              onClick={() => tag({ favorite, tag: state.tag })}
                            >
                              Set tag
                            </button>
                            <button
                              type="button"
                              style="cursor:pointer;font-family:inherit;font-size:13px;font-weight:600;color:#16594f;background-color:#eef8f5;border:1px solid #c8e6dd;border-radius:8px;padding:7px 12px;margin:4px"
                              onClick={() => promote({ favorite })}
                            >
                              Pin to top
                            </button>
                            <button
                              type="button"
                              style="cursor:pointer;font-family:inherit;font-size:13px;font-weight:600;color:#16594f;background-color:#eef8f5;border:1px solid #c8e6dd;border-radius:8px;padding:7px 12px;margin:4px"
                              onClick={() => unfavorite({ favorite })}
                            >
                              Remove
                            </button>
                          </article>
                        ),
                      )}
                  </section>
                )}
              </cf-tab-panel>
              <cf-tab-panel value="profile">
                {state.tab === "profile" && (
                  <section id="profile-picker" style="padding:20px 24px">
                    <h2 style="font-size:19px;margin:0 0 16px">Profiles</h2>
                    <div id="home-profile-summary">
                      {state.profiles.length === 0 && <p>No profiles yet.</p>}
                      {state.profiles.map((entry) => {
                        const label = profileLabel(entry);
                        const active = entry === chosen;
                        return (
                          <cf-hstack
                            wrap
                            align="center"
                            gap="2"
                            style="margin-bottom:12px"
                          >
                            <cf-avatar style="background-color:#dff4ea;color:#1b6051;font-weight:700">
                              {label.slice(0, 1)}
                            </cf-avatar>
                            <strong style="flex-grow:1">{label}</strong>
                            <a href={entry.target}>Open space</a>
                            {entry.retired
                              ? (
                                <button
                                  type="button"
                                  style="cursor:pointer;font-family:inherit;font-size:13px;font-weight:600;color:#16594f;background-color:#eef8f5;border:1px solid #c8e6dd;border-radius:8px;padding:7px 12px;margin:4px"
                                  onClick={() =>
                                    retire({ profile: entry, retired: false })}
                                >
                                  Restore
                                </button>
                              )
                              : active
                              ? (
                                <span style="font-size:12px;background-color:#e3f5ed;padding:4px 8px;border-radius:8px">
                                  default
                                </span>
                              )
                              : (
                                <div>
                                  <button
                                    type="button"
                                    style="cursor:pointer;font-family:inherit;font-size:13px;font-weight:600;color:#16594f;background-color:#eef8f5;border:1px solid #c8e6dd;border-radius:8px;padding:7px 12px;margin:4px"
                                    data-ui-action="SetDefaultProfile"
                                    onClick={() =>
                                      selectProfile({ profile: entry })}
                                  >
                                    Set default
                                  </button>
                                  <button
                                    type="button"
                                    style="cursor:pointer;font-family:inherit;font-size:13px;font-weight:600;color:#16594f;background-color:#eef8f5;border:1px solid #c8e6dd;border-radius:8px;padding:7px 12px;margin:4px"
                                    onClick={() =>
                                      retire({ profile: entry, retired: true })}
                                  >
                                    Retire
                                  </button>
                                </div>
                              )}
                          </cf-hstack>
                        );
                      })}
                      {chosen !== undefined && (
                        <section style="border:1px solid #c8e6dd;border-radius:12px;padding:16px;margin:16px 0">
                          <h3 style="font-size:15px;margin:0 0 12px">
                            Default profile
                          </h3>
                          {chosen.target}
                        </section>
                      )}
                      {state.profileRoot !== "" && (
                        <div style="border-top:1px solid #dae6e4;padding-top:16px;margin-top:16px">
                          <h3 style="font-size:15px;margin:0 0 8px">
                            New profile space
                          </h3>
                          <p style="font-size:13px;color:#455c57;margin:0 0 8px">
                            Each profile lives in its own public space with a
                            name, picture, and verified handles.
                          </p>
                          <cf-space-act
                            act="create"
                            root={state.profileRoot}
                            subjects={[{ role: "reader", subject: "everyone" }]}
                            verb="addProfile"
                          />
                        </div>
                      )}
                      {state.personas.length > 0 && (
                        <div style="border-top:1px solid #dae6e4;padding-top:16px;margin-top:16px">
                          <h3 style="font-size:15px;margin:0 0 8px">
                            Personas
                          </h3>
                          {state.personas.map((persona) => (
                            <p style="margin:6px 0">
                              <strong>
                                {persona.label === ""
                                  ? "Persona"
                                  : persona.label}
                              </strong>{" "}
                              <cf-principal value={persona.principal} />
                            </p>
                          ))}
                        </div>
                      )}
                    </div>
                  </section>
                )}
              </cf-tab-panel>
              <cf-tab-panel value="self">
                {state.tab === "self" && (
                  <section style="padding:20px 24px">
                    <h2 style="font-size:19px;margin:0 0 16px">Self</h2>
                    <h3 style="font-size:14px">Journal</h3>
                    <cf-input
                      aria-label="Journal entry"
                      placeholder="What are you attending to?"
                      value={state.thought}
                      oncf-input={editThought(state)}
                    />
                    <button
                      type="button"
                      style="cursor:pointer;font-family:inherit;font-size:13px;font-weight:600;color:#16594f;background-color:#eef8f5;border:1px solid #c8e6dd;border-radius:8px;padding:7px 12px;margin:4px"
                      onClick={() => record({ narrative: state.thought })}
                    >
                      Add entry
                    </button>
                    {state.journal.toSorted((a, b) => b.timestamp - a.timestamp)
                      .map((
                        entry,
                      ) => <p>{entry.narrative}</p>)}
                  </section>
                )}
              </cf-tab-panel>
              <cf-tab-panel value="agent-runs" id="home-agent-runs">
                {state.tab === "agent-runs" && (
                  <section style="padding:20px 24px">
                    <h2 style="font-size:19px;margin:0 0 16px">Agent runs</h2>
                    {state.runs.length === 0 && <p>No agent runs yet.</p>}
                    {state.runs.map((run) => (
                      <p>
                        {run.title}{" "}
                        <cf-badge style="background-color:#dff4ea">
                          {run.status}
                        </cf-badge>
                      </p>
                    ))}
                  </section>
                )}
              </cf-tab-panel>
              <cf-tab-panel value="chats" id="home-chats">
                {state.tab === "chats" && (
                  <section style="padding:20px 24px">
                    <h2 style="font-size:19px;margin:0 0 16px">Chats</h2>
                    {!state.shared.some((row) =>
                      row.kind === "chat" && row.membership === "saved"
                    ) && <p>No chats yet.</p>}
                    {state.shared.filter((row) =>
                      row.kind === "chat" && row.membership === "saved"
                    ).map((room) => (
                      <article style="padding:12px;background-color:#f7f7f9;border-radius:10px;margin-bottom:8px">
                        <strong>{room.title}</strong>
                        <p style="font-size:12px;color:#666">{room.host}</p>
                        <code>{room.did}</code>
                      </article>
                    ))}
                  </section>
                )}
              </cf-tab-panel>
              <cf-tab-panel value="social-spaces" id="home-social-spaces">
                {state.tab === "social-spaces" && (
                  <section style="padding:20px 24px">
                    <h2 style="font-size:19px;margin:0 0 12px">
                      Social spaces
                    </h2>
                    <p style="color:#666;font-size:13px">
                      Spaces you have saved, including looms and chats.
                      Archiving puts a space away. Your access and everyone
                      else's access stay the same.
                    </p>
                    <cf-input
                      aria-label="Find a social space"
                      placeholder="Find a social space…"
                      value={state.query}
                      oncf-input={editQuery(state)}
                    />
                    <div style="display:flex;flex-wrap:wrap;justify-content:space-between;gap:6px;margin:12px 0">
                      <div>
                        {kinds.map((option) => (
                          <button
                            type="button"
                            style="cursor:pointer;font-family:inherit;font-size:13px;background-color:white;border:1px solid #cbdad8;border-radius:24px;color:#21463f;padding:6px 12px;margin:3px"
                            aria-pressed={state.kind === option.id}
                            onClick={() => kind({ kind: option.id })}
                          >
                            {option.label}
                            {state.kind === option.id ? " ✓" : ""}
                          </button>
                        ))}
                      </div>
                      <div>
                        {memberships.map((option) => (
                          <button
                            type="button"
                            style="cursor:pointer;font-family:inherit;font-size:13px;background-color:white;border:1px solid #cbdad8;border-radius:24px;color:#21463f;padding:6px 12px;margin:3px"
                            aria-pressed={state.membership === option.id}
                            onClick={() => status({ membership: option.id })}
                          >
                            {option.label}
                            {state.membership === option.id ? " ✓" : ""}
                          </button>
                        ))}
                      </div>
                    </div>
                    <div id="home-social-space-list">
                      {!state.shared.some((row) =>
                        matches(
                          row.membership,
                          row.title,
                          row.did,
                          row.host,
                          row.kind,
                          state.membership,
                          state.kind,
                          state.query,
                        )
                      ) && <p>No social spaces match this view.</p>}
                      {state.shared.filter((row) =>
                        matches(
                          row.membership,
                          row.title,
                          row.did,
                          row.host,
                          row.kind,
                          state.membership,
                          state.kind,
                          state.query,
                        )
                      ).map((space) => (
                        <article style="padding:12px;border:1px solid #dae6e4;border-radius:10px;display:flex;flex-wrap:wrap;align-items:center;gap:8px;margin-top:8px">
                          <SpaceDetails space={space} />
                          {(space.membership === "saved" ||
                            space.membership === "archived") && (
                            <button
                              type="button"
                              style="cursor:pointer;font-family:inherit;font-size:13px;font-weight:600;color:#16594f;background-color:#eef8f5;border:1px solid #c8e6dd;border-radius:8px;padding:7px 12px;margin:4px"
                              onClick={() =>
                                archive({ space, revision: space.revision })}
                            >
                              {space.membership === "saved"
                                ? "Archive"
                                : "Restore"}
                            </button>
                          )}
                        </article>
                      ))}
                    </div>
                  </section>
                )}
              </cf-tab-panel>
            </cf-tabs>
          </section>
        </div>
      )
      : (
        <p style="font-family:system-ui,sans-serif;text-align:center;padding:32px;color:#425d5c">
          Home unavailable
        </p>
      ),
  };
});
