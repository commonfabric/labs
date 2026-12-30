/** Owner-checked actions and the private rows shared across Home panels. */

import {
  type BlobRef,
  type Confidential,
  type CurrentPrincipal,
  type Default,
  handler,
  type InstanceRef,
  isSyncing,
  isUnavailable,
  type MaxConfidentiality,
  type PerSession,
  type PerSpace,
  type PerUser,
  type Principal,
  principalOf,
  type RequiresOwner,
  type Verb,
} from "@commonfabric/pattern-language";

import type { Piece, Refusal, SharedSpace } from "./cards.tsx";
import { type InboxState, listedOffers, type Offer } from "./inbox.ts";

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

/** What a profile space exports (`patterns/system/profile`). */
export interface ProfileView {
  profile?: { principal: Principal; displayName: string; picture?: BlobRef };
}

/** Only the principal attested by the kernel can supply a profile name. */
export function profileName(entry: ProfileEntry) {
  if (isUnavailable(entry.target.profile) || isSyncing(entry.target.profile)) {
    return undefined;
  }
  const record = entry.target.profile;
  if (
    record === undefined ||
    principalOf(record.principal, "represents-principal") !== record.principal
  ) {
    return undefined;
  }
  return { name: record.displayName, principal: record.principal };
}

/** One profile space registered in Home. */
export interface ProfileEntry {
  target: InstanceRef<ProfileView>;
  address: string;
  retired: boolean;
  lastUsed: number;
}

/**
 * Reads the profile space's live display name. The space can be on another
 * server, so the name can still be loading. A space that is gone, or that the
 * viewer can no longer read, has no name to show.
 */
export function profileLabel(entry: ProfileEntry): string {
  if (isSyncing(entry.target.profile)) return "Loading…";
  if (isUnavailable(entry.target.profile)) return "Profile unavailable";
  const record = entry.target.profile;
  if (record === undefined || record.displayName.trim() === "") {
    return "Unnamed profile";
  }
  return record.displayName;
}

/** Private delegation credentials for an `IDENT-11` persona controlled by the owner. */
export interface Persona {
  principal: Principal;
  control: string;
  readsFor: string;
  profileAddress: string;
  label: string;
}

/** A private notice that an installed Home can still hold for an active run. */
interface AgentNotice {
  requestId: string;
  space: string;
  queue: string;
}

/** One agent request. `title` is its identifier. */
interface Run {
  title: string;
  status: string;
  space: Default<string, "">;
  queue: Default<string, "">;
}

interface Journal {
  narrative: string;
  timestamp: number;
}

/** A live piece whose reference the owner can offer to other patterns. */
export interface SavedPiece {
  /** Provider of the title, preview and pin action. */
  item: InstanceRef<{ title: string; toggle: Verb<void> }>;
}

/** The owner's private directory and activity. */
interface HomeInput extends InboxState {
  /** Optional custom heading for the owner's directory. */
  directory: PerSpace<Private<Default<{ label: string }[], []>>>;

  shared: PerSpace<Private<Default<SharedSpace[], []>>>;

  /** System lineage used to create new default-public Profile spaces from Home. */
  profileRoot: Default<string, "">;

  /** Profile spaces owned by this Home's principal, readable across spaces via Wish. */
  profiles: PerSpace<
    MaxConfidentiality<Default<ProfileEntry[], []>, readonly []>
  >;

  /** Selected default profile amongst `profiles`. */
  defaultProfile?: PerSpace<MaxConfidentiality<ProfileEntry, readonly []>>;

  /** Private `IDENT-11` / `IDENT-24` persona credentials controlled by this owner. */
  personas: PerSpace<Private<Default<Persona[], []>>>;

  journal: PerSpace<Private<Default<Journal[], []>>>;
  agentNotices: PerSpace<Private<Default<AgentNotice[], []>>>;
  runs: PerSpace<Private<Default<Run[], []>>>;
  refusals: PerSpace<Private<Default<Refusal[], []>>>;
  membership: PerSession<Private<Default<string, "saved">>>;
  kind: Draft;
  query: Draft;

  thought: Draft;
  tag: Draft;

  owner: Principal;
  spaceActs: PerSpace<Private<Default<SpaceAct[], []>>>;
  receipts: PerSpace<Private<Default<{ runId: string; step: string }[], []>>>;
  protocolRuns: PerSpace<Private<Default<ProtocolRun[], []>>>;
  spaces: PerSpace<Private<Default<Space[], []>>>;
  defaultAppUrl: Preference;
  tab: PerSession<Private<Default<string, "spaces">>>;
  selected: Draft;
  title: Draft;
  spaceLabel: Draft;

  /** References saved for reuse. The provider controls access to its content. */
  savedPieces: PerSpace<Private<Default<SavedPiece[], []>>>;

  selectedPiece?: PerSpace<Private<SavedPiece>>;

  pieces: PerSpace<Private<Default<Piece[], []>>>;
  favorites: PerSpace<Private<Default<Favorite[], []>>>;
}

/** Every durable action requires the authenticated Home owner. */
export function requireOwner(owner: Principal, issuer: Principal): void {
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

/** A worker records a run without copying its prompt or result into Home. */
const announceAgent = handler<
  RequiresOwner<
    { requestId: string; space: string; queue: string; status: string }
  >,
  Pick<HomeInput, "owner" | "agentNotices" | "runs">
>(({ requestId, space, queue, status }, state, { issuer }) => {
  requireOwner(state.owner, issuer);
  // Only an installed notice follows a run that changes queues. Replacing
  // it keeps the notice creation site in the lock for a server rollback.
  const notice = state.agentNotices.find((r) => r.requestId === requestId);
  if (notice !== undefined) {
    const ended = status === "removed" || status === "completed" ||
      status === "canceled";
    if (ended || notice.space !== space || notice.queue !== queue) {
      state.agentNotices.remove(notice);
      if (!ended) state.agentNotices.push({ requestId, space, queue });
    }
  }
  const run = state.runs.find((r) => r.title === requestId);
  if (status === "removed") {
    if (run !== undefined) state.runs.remove(run);
    return;
  }
  if (
    run !== undefined &&
    (run.status === "Completed" || run.status === "Canceled")
  ) return;
  const label = status === "completed"
    ? "Completed"
    : status === "canceled"
    ? "Canceled"
    : status === "claimed"
    ? "In progress"
    : "Waiting for a harness";
  if (run === undefined) {
    state.runs.push({ title: requestId, status: label, space, queue });
  } else {
    run.status = label;
    run.space = space;
    run.queue = queue;
  }
});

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

const acceptOffer = handler<
  RequiresOwner<{ delivery: Offer }>,
  Pick<
    HomeInput,
    "owner" | "blocked" | "choices" | "offers" | "spaces" | "protocolRuns"
  >
>(({ delivery }, state, { issuer }) => {
  requireOwner(state.owner, issuer);
  const item = listedOffers(state.offers, state.choices, state.blocked)
    .find((row) => row === delivery);
  if (item === undefined) return;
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

/** Lists a space, or names a listed one, and empties the label field. */
const addSpace = handler<
  { did: string; name: string },
  Pick<HomeInput, "owner" | "spaces" | "spaceLabel">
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
  state.spaceLabel = "";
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

/** Lists a new piece and empties its title field. */
const createPiece = handler<
  { did: string; title: string; task: boolean },
  Pick<HomeInput, "owner" | "spaces" | "pieces" | "title">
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
  state.title = "";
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

/** Registers a created or existing Profile space and defaults to the first active one. */
const addProfile = handler<
  RequiresOwner<{
    root: string;
    target?: InstanceRef<ProfileView>;
    subjects?: { role: string; subject: string }[];
  }>,
  Picker
>(({ root, target }, state, { issuer, time }) => {
  requireOwner(state.owner, issuer);
  if (target === undefined) return;
  const existing = state.profiles.find((row) =>
    row.target === target || (root !== "" && row.address === root)
  );
  if (existing !== undefined) {
    existing.retired = false;
    existing.lastUsed = time;
    if (state.defaultProfile === undefined) state.defaultProfile = existing;
    return;
  }
  state.profiles.push({
    target,
    address: root,
    retired: false,
    lastUsed: time,
  });
  if (state.defaultProfile === undefined) {
    state.defaultProfile = state.profiles.at(-1);
  }
});

const chooseProfile = handler<RequiresOwner<{ profile: ProfileEntry }>, Picker>(
  ({ profile }, state, { issuer, time }) => {
    requireOwner(state.owner, issuer);
    const row = state.profiles.find((p) => p === profile);
    if (row === undefined || row.retired) return;
    row.lastUsed = time;
    state.defaultProfile = row;
  },
);

const setRetired = handler<
  RequiresOwner<{ profile: ProfileEntry; retired: boolean }>,
  Picker
>(
  ({ profile, retired }, state, { issuer }) => {
    requireOwner(state.owner, issuer);
    const row = state.profiles.find((p) => p === profile);
    if (row === undefined || row === state.defaultProfile) return;
    row.retired = retired;
  },
);

type Personas = Pick<HomeInput, "owner" | "personas">;

const recordPersona = handler<
  RequiresOwner<{
    principal: Principal;
    control: string;
    readsFor: string;
    profileAddress: string;
    label: string;
  }>,
  Personas
>(
  (
    { principal, control, readsFor, profileAddress, label },
    state,
    { issuer },
  ) => {
    requireOwner(state.owner, issuer);
    if (control === "") throw new Error("Missing control statement.");
    const existing = state.personas.find((row) => row.principal === principal);
    if (existing !== undefined) {
      existing.control = control;
      existing.readsFor = readsFor;
      existing.profileAddress = profileAddress;
      existing.label = label.trim();
      return;
    }
    state.personas.push({
      principal,
      control,
      readsFor,
      profileAddress,
      label: label.trim(),
    });
  },
);

const updatePersonaReadsFor = handler<
  RequiresOwner<{ principal: Principal; readsFor: string }>,
  Personas
>(({ principal, readsFor }, state, { issuer }) => {
  requireOwner(state.owner, issuer);
  const existing = state.personas.find((row) => row.principal === principal);
  if (existing !== undefined) existing.readsFor = readsFor;
});

const removePersona = handler<
  RequiresOwner<{ principal: Principal }>,
  Personas
>(({ principal }, state, { issuer }) => {
  requireOwner(state.owner, issuer);
  const existing = state.personas.find((row) => row.principal === principal);
  if (existing !== undefined) state.personas.remove(existing);
});

/** Records an entry and empties its field. */
const addJournalEntry = handler<
  { narrative: string },
  Pick<HomeInput, "owner" | "journal" | "thought">
>(({ narrative }, state, { issuer, time }) => {
  requireOwner(state.owner, issuer);
  if (narrative.trim() !== "") {
    state.journal.push({ narrative, timestamp: time });
    state.thought = "";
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
  join,
  leave,
  openSpace,
  pin,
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
};

/** Names each run and its current status for the harness. */
export function agentRuns(runs: Run[]) {
  return runs.map((r) => ({
    queue: r.queue,
    requestId: r.title,
    space: r.space,
    status: r.status === "Completed"
      ? "completed"
      : r.status === "Canceled"
      ? "canceled"
      : r.status === "In progress"
      ? "claimed"
      : "pending",
  }));
}
