/** Owner-checked actions and the private rows shared across Home panels. */

import {
  type AdmitsSender,
  type Confidential,
  type CurrentPrincipal,
  type Default,
  handler,
  type MaxConfidentiality,
  type PerSession,
  type PerSpace,
  type PerUser,
  type Principal,
  type RepresentsCurrentUser,
  type RequiresOwner,
} from "@commonfabric/pattern-language";

import type { Piece, Refusal, SharedSpace } from "./cards.tsx";

interface Favorite {
  piece: Piece;
  tag: string;
  order: number;
}

type Private<T> = Confidential<
  T,
  readonly [{
    type: "https://commonfabric.org/cfc/atom/User";
    subject: CurrentPrincipal;
  }]
>;

/** A private setting that follows the owner across sessions. */
type Preference = PerUser<Private<Default<string, "">>>;

/** Disposable editor or navigation state for one browser session. */
type Draft = PerSession<Private<Default<string, "">>>;

/** Text supplied by a row editor. */
type Edit = { detail: { value: string } };

interface Space {
  membershipId: string;
  role: string;
  name: string;
  did: string;
}

/** The public identity the Home owner has chosen for conversations. */
interface ChatProfile {
  /** The core attests the identity on creation (LANG-123). */
  principal: RepresentsCurrentUser<Principal>;

  /** Display name entered for sharing with chat participants. */
  name: string;
}

interface Profile {
  name: string;
  retired: boolean;
  lastUsed: number;
}

interface Run {
  title: string;
  status: string;
}

interface Journal {
  narrative: string;
  timestamp: number;
}

/** The owner's private directory and activity. */
interface HomeInput {
  /** Optional custom heading for the owner's directory. */
  directory: PerSpace<Private<Default<{ label: string }[], []>>>;

  shared: PerSpace<Private<Default<SharedSpace[], []>>>;
  profiles: PerSpace<Private<Default<Profile[], []>>>;
  defaultProfile: Preference;
  journal: PerSpace<Private<Default<Journal[], []>>>;
  runs: PerSpace<Private<Default<Run[], []>>>;
  refusals: PerSpace<Private<Default<Refusal[], []>>>;
  membership: PerSession<Private<Default<string, "saved">>>;
  kind: Draft;
  query: Draft;
  profileName: Draft;
  chatName: PerSession<Default<string, "">>;

  /** At most one explicitly published profile. Private names stay in profiles. */
  chatProfiles: MaxConfidentiality<Default<ChatProfile[], []>, readonly []>;

  thought: Draft;
  tag: Draft;

  owner: Principal;
  spaceActs: PerSpace<Private<Default<SpaceAct[], []>>>;
  receipts: PerSpace<Private<Default<{ runId: string; step: string }[], []>>>;
  protocolRuns: PerSpace<Private<Default<ProtocolRun[], []>>>;
  choices: PerSpace<Private<Default<{ delivery: Offer }[], []>>>;
  offers: MaxConfidentiality<Default<Offer[], []>, readonly []>;
  spaces: PerSpace<Private<Default<Space[], []>>>;
  defaultAppUrl: Preference;
  tab: PerSession<Private<Default<string, "spaces">>>;
  selected: Draft;
  title: Draft;
  spaceLabel: Draft;
  pieces: PerSpace<Private<Default<Piece[], []>>>;
  favorites: PerSpace<Private<Default<Favorite[], []>>>;
}

/** Every durable action requires the authenticated Home owner. */
function requireOwner(owner: Principal, issuer: Principal): void {
  if (owner !== issuer) {
    throw new Error("Only the Home owner can make this change.");
  }
}

/** Public creation data and the callback target, private to the Home owner. */
interface SpaceAct {
  runId: string;
  proposal: string;
  complete: boolean;
}

const startSpaceAct = handler<
  RequiresOwner<{ runId: string; proposal: string }>,
  Pick<HomeInput, "owner" | "spaceActs">
>(({ runId, proposal }, state, { issuer }) => {
  requireOwner(state.owner, issuer);
  if (!state.spaceActs.some((row) => row.runId === runId)) {
    state.spaceActs.push({ runId, proposal, complete: false });
  }
});

const acknowledgeSpaceAct = handler<
  RequiresOwner<{ runId: string; step: string }>,
  Pick<HomeInput, "owner" | "spaceActs" | "receipts">
>(({ runId, step }, state, { issuer }) => {
  requireOwner(state.owner, issuer);
  const run = state.spaceActs.find((row) => row.runId === runId);
  if (run === undefined || run.complete) return;
  if (step === "complete") {
    run.complete = true;
  } else if (
    !state.receipts.some((row) => row.runId === runId && row.step === step)
  ) {
    state.receipts.push({ runId, step });
  }
});

/** A durable intent. The row reference identifies every step of this run. */
interface ProtocolRun {
  kind: string;
  did: string;
  instance: string;
  invitationId: string;
  needsSecret: boolean;
  membershipId: string;
  complete: boolean;
}

/** Delivery from an authenticated sender, awaiting the owner's choice. */
interface Offer {
  fromPrincipal: Principal;
  did: string;
  instance: string;
  invitationId: string;
  note: string;
}

/** The membership seen at the beginning guards a delayed directory write. */
type Directory = Pick<HomeInput, "owner" | "protocolRuns" | "spaces">;

const join = handler<
  { did: string; instance: string; invitationId: string; needsSecret: boolean },
  Directory
>(({ did, instance, invitationId, needsSecret }, state, { issuer }) => {
  requireOwner(state.owner, issuer);
  const row = state.spaces.find((r) => r.did === did);
  state.protocolRuns.push({
    kind: "join",
    did,
    instance,
    invitationId,
    needsSecret,
    membershipId: row === undefined ? "" : row.membershipId,
    complete: false,
  });
});

const leave = handler<
  { did: string; instance: string; membershipId: string },
  Directory
>(({ did, instance, membershipId }, state, { issuer }) => {
  requireOwner(state.owner, issuer);
  const row = state.spaces.find((r) => r.did === did);
  if (
    membershipId === "" || row === undefined ||
    row.membershipId !== membershipId
  ) {
    throw new Error("Membership changed");
  }
  state.protocolRuns.push({
    kind: "leave",
    did,
    instance,
    membershipId,
    invitationId: "",
    needsSecret: false,
    complete: false,
  });
});

// A sender can append without learning whether any other offer exists.
const offer = handler<
  AdmitsSender<
    { did: string; instance: string; invitationId: string; note: string }
  >,
  Pick<HomeInput, "offers">
>(({ did, instance, invitationId, note }, state, { issuer }) => {
  state.offers.push({
    fromPrincipal: issuer,
    did,
    instance,
    invitationId,
    note,
  });
});

const acceptOffer = handler<
  { delivery: Offer },
  Pick<HomeInput, "owner" | "choices" | "offers" | "spaces" | "protocolRuns">
>(({ delivery }, state, { issuer }) => {
  requireOwner(state.owner, issuer);
  const item = state.offers.find((r) => r === delivery);
  if (
    item === undefined || state.choices.some((c) => c.delivery === delivery)
  ) return;
  state.choices.push({ delivery });
  const row = state.spaces.find((r) => r.did === item.did);
  state.protocolRuns.push({
    kind: "join",
    did: item.did,
    instance: item.instance,
    invitationId: item.invitationId,
    needsSecret: false,
    membershipId: row === undefined ? "" : row.membershipId,
    complete: false,
  });
});

const dismissOffer = handler<
  { delivery: Offer },
  Pick<HomeInput, "owner" | "choices" | "offers">
>(({ delivery }, state, { issuer }) => {
  requireOwner(state.owner, issuer);
  const item = state.offers.find((r) => r === delivery);
  if (
    item !== undefined && !state.choices.some((c) => c.delivery === delivery)
  ) state.choices.push({ delivery });
});

// Commit the directory change and completion together. The entry identifier
// comes from the target's `me` view and survives role changes (SHARE-21).
const recordSpace = handler<
  { run: ProtocolRun; membershipId: string; role: string },
  Directory
>(({ run, membershipId, role }, state, { issuer }) => {
  requireOwner(state.owner, issuer);
  const intent = state.protocolRuns.find((r) => r === run);
  if (intent === undefined || intent.complete || intent.kind !== "join") return;
  if (membershipId === "" || role === "") throw new Error("Missing membership");
  const row = state.spaces.find((r) => r.did === intent.did);
  if (row === undefined) {
    state.spaces.push({ did: intent.did, name: "", membershipId, role });
  } else if (
    row.membershipId === intent.membershipId ||
    row.membershipId === membershipId
  ) {
    row.membershipId = membershipId;
    row.role = role;
  }
  intent.complete = true;
});

const removeMembership = handler<
  { run: ProtocolRun; membershipId: string },
  Directory
>(({ run, membershipId }, state, { issuer }) => {
  requireOwner(state.owner, issuer);
  const intent = state.protocolRuns.find((r) => r === run);
  if (
    intent === undefined || intent.complete || intent.kind !== "leave" ||
    intent.membershipId !== membershipId
  ) return;
  const row = state.spaces.find((r) => r.did === intent.did);
  if (row !== undefined && row.membershipId === membershipId) {
    state.spaces.remove(row);
  }
  intent.complete = true;
});

const selectTab = handler<{ tab: string }, Pick<HomeInput, "owner" | "tab">>(
  ({ tab }, state, { issuer }) => {
    requireOwner(state.owner, issuer);
    state.tab = tab;
  },
);

const editSpaceLabel = handler<Edit, Pick<HomeInput, "owner" | "spaceLabel">>(
  ({ detail }, state, { issuer }) => {
    requireOwner(state.owner, issuer);
    state.spaceLabel = detail.value;
  },
);

const setUrl = handler<Edit, Pick<HomeInput, "owner" | "defaultAppUrl">>(
  ({ detail }, state, { issuer }) => {
    requireOwner(state.owner, issuer);
    state.defaultAppUrl = detail.value;
  },
);

const addSpace = handler<
  { did: string; name: string },
  Pick<HomeInput, "owner" | "spaces">
>(({ did, name }, state, { issuer }) => {
  requireOwner(state.owner, issuer);
  const label = name.trim();
  if (did === "" && label === "") return;
  const row = state.spaces.find((r) =>
    r.did === did && (did !== "" || r.name === label)
  );
  if (row === undefined) {
    state.spaces.push({ did, name: label, membershipId: "", role: "" });
  } else if (label !== "") row.name = label;
});

const renameSpace = handler<
  { did: string; name: string },
  Pick<HomeInput, "owner" | "spaces">
>(({ did, name }, state, { issuer }) => {
  requireOwner(state.owner, issuer);
  if (did === "") return;
  const row = state.spaces.find((r) => r.did === did);
  if (row !== undefined) row.name = name;
});

const removeSpace = handler<
  { space: Space },
  Pick<HomeInput, "owner" | "spaces">
>(({ space }, state, { issuer }) => {
  requireOwner(state.owner, issuer);
  const row = state.spaces.find((r) => r === space);
  if (row !== undefined && row.membershipId === "") state.spaces.remove(row);
});

const adoptSpace = handler<
  { name: string; did: string },
  Pick<HomeInput, "owner" | "spaces">
>(({ name, did }, state, { issuer }) => {
  requireOwner(state.owner, issuer);
  if (did === "" || name === "") return;
  const old = state.spaces.find((row) => row.did === "" && row.name === name);
  if (old === undefined) return;
  const current = state.spaces.find((row) => row.did === did);
  if (current === undefined) old.did = did;
  else {
    current.name = name;
    state.spaces.remove(old);
  }
});

const openSpace = handler<
  { did: string },
  Pick<HomeInput, "owner" | "selected">
>(({ did }, state, { issuer }) => {
  requireOwner(state.owner, issuer);
  state.selected = did;
});

const editTitle = handler<Edit, Pick<HomeInput, "owner" | "title">>(
  ({ detail }, state, { issuer }) => {
    requireOwner(state.owner, issuer);
    state.title = detail.value;
  },
);

const createPiece = handler<
  { did: string; title: string; task: boolean },
  Pick<HomeInput, "owner" | "spaces" | "pieces">
>(({ did, title, task }, state, { issuer }) => {
  requireOwner(state.owner, issuer);
  if (
    did === "" || title.trim() === "" ||
    !state.spaces.some((row) => row.did === did)
  ) return;
  state.pieces.push({
    did,
    title: title.trim(),
    task,
    summary: "",
    done: false,
  });
});

const toggleTask = handler<
  { piece: Piece },
  Pick<HomeInput, "owner" | "pieces">
>(({ piece }, state, { issuer }) => {
  requireOwner(state.owner, issuer);
  const current = state.pieces.find((row) => row === piece);
  if (current !== undefined && current.task) current.done = !current.done;
});

const addFavorite = handler<
  { piece: Piece },
  Pick<HomeInput, "owner" | "pieces" | "favorites">
>(({ piece }, state, { issuer }) => {
  requireOwner(state.owner, issuer);
  const current = state.pieces.find((row) => row === piece);
  if (
    current === undefined ||
    state.favorites.some((row) => row.piece === current)
  ) return;
  state.favorites.push({
    piece: current,
    tag: "",
    order: state.favorites.length,
  });
});

const removeFavorite = handler<
  { favorite: Favorite },
  Pick<HomeInput, "owner" | "favorites">
>(({ favorite }, state, { issuer }) => {
  requireOwner(state.owner, issuer);
  const current = state.favorites.find((row) => row === favorite);
  if (current !== undefined) state.favorites.remove(current);
});

const editTag = handler<
  { favorite: Favorite; tag: string },
  Pick<HomeInput, "owner" | "favorites">
>(({ favorite, tag }, state, { issuer }) => {
  requireOwner(state.owner, issuer);
  const current = state.favorites.find((row) => row === favorite);
  if (current !== undefined) current.tag = tag.trim();
});

const pin = handler<
  { favorite: Favorite },
  Pick<HomeInput, "owner" | "favorites">
>(({ favorite }, state, { issuer, time }) => {
  requireOwner(state.owner, issuer);
  const current = state.favorites.find((row) => row === favorite);
  if (current !== undefined) current.order = 0 - time;
});

/** Keeps the empty state and the filtered list on the same predicate. */
export function matches(
  status: string,
  title: string,
  did: string,
  host: string,
  type: string,
  membership: string,
  kind: string,
  query: string,
): boolean {
  const text = query.trim().toLowerCase();
  const inBucket = membership === "other"
    ? status !== "saved" && status !== "archived" &&
      status !== "deleted"
    : status === membership;
  return inBucket && (kind === "" || kind === type) &&
    (text === "" || title.toLowerCase().includes(text) ||
      did.toLowerCase().includes(text) ||
      host.toLowerCase().includes(text) ||
      type.toLowerCase().includes(text));
}

type Catalog = Pick<HomeInput, "owner" | "shared">;
const registerSharedSpace = handler<
  { did: string; title: string; host: string; kind: string; receipt: string },
  Catalog
>(({ did, title, host, kind, receipt }, state, { issuer }) => {
  requireOwner(state.owner, issuer);
  if (did === "" || host === "" || kind === "") return;
  if (
    state.shared.some((row) =>
      row.did === did || (receipt !== "" && row.receipt === receipt)
    )
  ) return;
  state.shared.push({
    did,
    title,
    host,
    kind,
    receipt,
    membership: "saved",
    revision: 1,
  });
});

const changeMembership = handler<
  { space: SharedSpace; revision: number },
  Catalog
>(({ space, revision }, state, { issuer }) => {
  requireOwner(state.owner, issuer);
  const row = state.shared.find((r) => r === space);
  if (row === undefined || row.revision !== revision) {
    throw new Error("The collection changed. Review it and choose again.");
  }
  if (row.membership !== "saved" && row.membership !== "archived") return;
  row.membership = row.membership === "saved" ? "archived" : "saved";
  row.revision += 1;
});

const retitleSharedSpace = handler<{ did: string; title: string }, Catalog>(
  ({ did, title }, state, { issuer }) => {
    requireOwner(state.owner, issuer);
    const row = state.shared.find((r) => r.did === did);
    if (row === undefined || row.membership === "deleted") return;
    row.title = title;
    row.revision += 1;
  },
);

const removeSharedSpace = handler<{ did: string; revision: number }, Catalog>(
  ({ did, revision }, state, { issuer }) => {
    requireOwner(state.owner, issuer);
    const row = state.shared.find((r) => r.did === did);
    if (
      row !== undefined && row.revision === revision && row.receipt === "" &&
      row.membership !== "deleted"
    ) state.shared.remove(row);
  },
);

const filterMembership = handler<
  { membership: string },
  Pick<HomeInput, "owner" | "membership">
>(({ membership }, state, { issuer }) => {
  requireOwner(state.owner, issuer);
  state.membership = membership;
});

const filterKind = handler<{ kind: string }, Pick<HomeInput, "owner" | "kind">>(
  ({ kind }, state, { issuer }) => {
    requireOwner(state.owner, issuer);
    state.kind = kind;
  },
);
type Picker = Pick<HomeInput, "owner" | "profiles" | "defaultProfile">;
const createProfile = handler<
  { name: string },
  Picker & Pick<HomeInput, "profileName">
>(
  ({ name }, state, { issuer, time }) => {
    requireOwner(state.owner, issuer);
    const label = name.trim();
    if (label === "" || state.profiles.some((row) => row.name === label)) {
      return;
    }
    if (state.profiles.length === 0) state.defaultProfile = label;
    state.profiles.push({ name: label, lastUsed: time, retired: false });
    state.profileName = "";
  },
);

const renameProfile = handler<{ profile: Profile; name: string }, Picker>(
  ({ profile, name }, state, { issuer }) => {
    requireOwner(state.owner, issuer);
    const label = name.trim();
    if (
      !state.profiles.includes(profile) || profile.retired || label === "" ||
      state.profiles.some((row) => row.name === label)
    ) return;
    if (state.defaultProfile === profile.name) state.defaultProfile = label;
    profile.name = label;
  },
);

const chooseProfile = handler<{ profile: Profile }, Picker>(
  ({ profile }, state, { issuer, time }) => {
    requireOwner(state.owner, issuer);
    const row = state.profiles.find((p) => p === profile);
    if (row === undefined || row.retired) return;
    row.lastUsed = time;
    state.defaultProfile = row.name;
  },
);

const setRetired = handler<{ profile: Profile; retired: boolean }, Picker>(
  ({ profile, retired }, state, { issuer }) => {
    requireOwner(state.owner, issuer);
    const row = state.profiles.find((p) => p === profile);
    if (row === undefined || row.name === state.defaultProfile) return;
    row.retired = retired;
  },
);

const addJournalEntry = handler<
  { narrative: string },
  Pick<HomeInput, "owner" | "journal">
>(({ narrative }, state, { issuer, time }) => {
  requireOwner(state.owner, issuer);
  if (narrative.trim() !== "") {
    state.journal.push({ narrative, timestamp: time });
  }
});

const editQuery = handler<Edit, Pick<HomeInput, "owner" | "query">>(
  ({ detail }, state, { issuer }) => {
    requireOwner(state.owner, issuer);
    state.query = detail.value;
  },
);

const editTagDraft = handler<Edit, Pick<HomeInput, "owner" | "tag">>(
  ({ detail }, state, { issuer }) => {
    requireOwner(state.owner, issuer);
    state.tag = detail.value;
  },
);

const editChatName = handler<Edit, Pick<HomeInput, "owner" | "chatName">>(
  ({ detail }, state, { issuer }) => {
    requireOwner(state.owner, issuer);
    state.chatName = detail.value;
  },
);

/** Publishes only the name supplied for chat, independently of the private picker. */
const publishChatProfile = handler<
  RequiresOwner<{ name: string }>,
  Pick<HomeInput, "owner" | "chatProfiles" | "chatName">
>(({ name }, state, { issuer }) => {
  requireOwner(state.owner, issuer);
  const label = name.trim();
  if (label === "") throw new Error("Enter a chat display name.");
  for (const profile of state.chatProfiles) state.chatProfiles.remove(profile);
  state.chatProfiles.push({ principal: issuer, name: label });
  state.chatName = "";
});

const withdrawChatProfile = handler<
  RequiresOwner<void>,
  Pick<HomeInput, "owner" | "chatProfiles">
>((_, state, { issuer }) => {
  requireOwner(state.owner, issuer);
  for (const profile of state.chatProfiles) state.chatProfiles.remove(profile);
});

const editProfileName = handler<Edit, Pick<HomeInput, "owner" | "profileName">>(
  ({ detail }, state, { issuer }) => {
    requireOwner(state.owner, issuer);
    state.profileName = detail.value;
  },
);

const editThought = handler<Edit, Pick<HomeInput, "owner" | "thought">>(
  ({ detail }, state, { issuer }) => {
    requireOwner(state.owner, issuer);
    state.thought = detail.value;
  },
);

export type { HomeInput };
export {
  acceptOffer,
  acknowledgeSpaceAct,
  addFavorite,
  addJournalEntry,
  addSpace,
  adoptSpace,
  changeMembership,
  chooseProfile,
  createPiece,
  createProfile,
  dismissOffer,
  editChatName,
  editProfileName,
  editQuery,
  editSpaceLabel,
  editTag,
  editTagDraft,
  editThought,
  editTitle,
  filterKind,
  filterMembership,
  join,
  leave,
  offer,
  openSpace,
  pin,
  publishChatProfile,
  recordSpace,
  registerSharedSpace,
  removeFavorite,
  removeMembership,
  removeSharedSpace,
  removeSpace,
  renameProfile,
  renameSpace,
  retitleSharedSpace,
  selectTab,
  setRetired,
  setUrl,
  startSpaceAct,
  toggleTask,
  withdrawChatProfile,
};
