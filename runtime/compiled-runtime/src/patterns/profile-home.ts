/**
 * Faithful `ProfileHome`, `profileFace`, and `PrivateInbox` (`ShareInbox`)
 * pattern module and compiled relational workspace backed by
 * `SqliteTupleStore`, `SplitCfcEngine`, `WasmCoreEngine`, kernel
 * `represents-principal` and per-slot `authored-by` integrity claims, Loom
 * `RequiresIntegrity` floors, and `OwnerPrivate` per-user inbox partitions.
 */

import { cfcAtom } from "@commonfabric/api/cfc";

import {
  type ActorContext,
  createRowLabelHeader,
  EMPTY_INTEG_ID,
  PUBLIC_CONF_ID,
  SplitCfcEngine,
} from "../cfc/mod.ts";
import { compilePatternSource } from "../compiler/mod.ts";
import { SqliteTupleStore } from "../store/mod.ts";
import type {
  ConfClassId,
  IntegRecordId,
  PlanBundle,
  RelationId,
  RelationSchema,
  RowLabelHeader,
  ScalarValue,
  StoredTuple,
  TupleSlotMeta,
  WorkCounters,
  ZSetDelta,
} from "../types.ts";
import { createWorkCounters } from "../types.ts";
import {
  type TrustedChromeVisualState,
  TrustedSurfaceHostChrome,
  TrustedSurfacePolicyError,
  TrustedSurfaceVerifier,
} from "../ui/mod.ts";
import { encodeBinaryTuple, WasmCoreEngine } from "../vm/mod.ts";
import {
  authoredByAtom,
  readPrincipalClaimFromInteg,
  representsPrincipalAtom,
} from "./entity-id.ts";

/** Trusted surface ID matching `patterns/system/profile-home/profile-home.tsx`. */
export const TRUSTED_PROFILE_HOME_SURFACE = "ProfileHome";

/** Trusted action ID matching `patterns/system/profile-home/profile-home.tsx`. */
export const TRUSTED_PROFILE_EDIT_ACTION = "EditProfile";

/** Trusted surface ID for `PrivateInbox` recovery (`PrivateInboxRefusalSurface`). */
export const PRIVATE_INBOX_REFUSAL_SURFACE = "PrivateInboxRefusalSurface";

/** Trusted action ID for replacing a refused `PrivateInbox`. */
export const REPLACE_REFUSED_PRIVATE_INBOX_ACTION =
  "ReplaceRefusedPrivateInbox";

/** Integrity atom type tagging Loom-verified external identities. */
export const LOOM_VERIFIED_EXTERNAL_IDENTITY_INTEGRITY =
  "cfc-loom-verified-external-identity";

/** Pre-seeded principal DIDs across `ProfileHome` and companion spaces. */
export const ALICE_DID = "did:key:z6MkAliceChen";
export const BOB_DID = "did:key:z6MkBobRivera";
export const CHARLIE_DID = "did:key:z6MkCharlieKim";
export const VISITOR_DID = "did:key:z6MkGuestVisitor";
export const LOOM_VERIFIER_DID = "did:key:z6MkLoomVerifier";

/** Profile slot names carrying individual `authored-by` integrity claims. */
export type ProfileAuthoredSlot = "name" | "avatar" | "picture" | "bio";

/** Optional `<TrustedSurface>` gesture overrides for negative security tests. */
export interface TrustedProfileGestureOverride {
  /** Override `surfaceId` presented in the attestation. */
  readonly surfaceId?: string;

  /** Override `actionId` presented by the caller. */
  readonly actionId?: string;

  /** Override `planHash` presented in the attestation. */
  readonly planHash?: string;

  /** Override `sourceState` (`"confirmed"` by default). */
  readonly sourceState?: "confirmed" | "optimistic";

  /** Override `guardScope` (`"user"` by default). */
  readonly guardScope?: "space" | "user" | "session";

  /** Override `containsIframe` (`false` by default). */
  readonly containsIframe?: boolean;

  /** Override visual chrome properties (`dwellMs`, `opacity`, etc.). */
  readonly visualState?: Partial<TrustedChromeVisualState>;

  /** Override gesture nonce for replay testing. */
  readonly gestureNonce?: string;

  /** When `true`, skips `<TrustedSurface>` attestation and fails closed. */
  readonly bypassTrustedSurface?: boolean;
}

/** External profile link stored on a `ProfileHome` record. */
export interface ProfileExternalLink {
  /** Link record primary key. */
  readonly id: string;

  /** Display label for the external link. */
  readonly label: string;

  /** Validated `http(s)://` destination URL. */
  readonly url: string;
}

/** Loom-verified external identity claim attached to a `ProfileHome`. */
export interface VerifiedExternalIdentity {
  /** Identity provider claim type (e.g. `"github.login"`). */
  readonly type: string;

  /** Verified external handle or identifier. */
  readonly value: string;

  /** ISO-8601 verification timestamp. */
  readonly verifiedAt: string;

  /** DID of the Loom verifier principal that minted the claim. */
  readonly issuerDid: string;
}

/** Private share-offer item delivered into a user's isolated `ShareInbox`. */
export interface ShareInboxOffer {
  /** Offer primary key. */
  readonly id: string;

  /** Offer category. */
  readonly kind: "fabrichat-room-offer" | "piece-share" | "topic-invite";

  /** Human-readable offer summary. */
  readonly title: string;

  /** Target resource identifier. */
  readonly resourceId: string;

  /** Sender principal DID verified against `actorPrincipal` at delivery time. */
  readonly fromPrincipalDid: string;

  /** Recipient principal DID owning the `OwnerPrivate` partition. */
  readonly toPrincipalDid: string;

  /** Lifecycle state of the offer. */
  readonly status: "pending" | "accepted" | "dismissed";

  /** ISO-8601 delivery timestamp. */
  readonly deliveredAt: string;

  /** Optional target FabriChat room ID. */
  readonly roomId?: string;
}

/**
 * Canonical `profileFace` union matching
 * `patterns/system/profile-face/profile-face.ts`.
 */
export type ProfileFace =
  | { readonly picture: Uint8Array }
  | { readonly avatar: string }
  | Record<PropertyKey, never>;

/** Face projection returned by `profileFace()`, honoring per-slot `authored-by`. */
export interface ProfileFaceView {
  /** Profile record identifier (`principalDid` for default `#profile`). */
  readonly profileId: string;

  /** Principal DID extracted from the kernel `represents-principal` atom. */
  readonly principalDid: string;

  /** Profile display name (verified when `writtenPrincipalOf(name) === owner`). */
  readonly name: string;

  /** Owner-authored picture bytes when `writtenPrincipalOf(picture) === owner`. */
  readonly picture?: Uint8Array;

  /**
   * Owner-authored avatar string when no owner-authored `picture` is present
   * and `writtenPrincipalOf(avatar) === owner` (or fallback display avatar when
   * `picture` is active).
   */
  readonly avatar: string | undefined;

  /** Exact `{ picture } | { avatar } | {}` union matching `profile-face.ts`. */
  readonly face: ProfileFace;

  /** Whether an owner-authored `picture` or `avatar` satisfied `profileFace`. */
  readonly writerVerified: boolean;
}

/** Full materialized `ProfileHome` record. */
export interface ProfileHomeRecord {
  /** Profile cell identifier (`principalDid` for primary `#profile`). */
  readonly profileId: string;

  /** Owner principal DID. */
  readonly principalDid: string;

  /** Display name. */
  readonly name: string;

  /** Fallback emoji or text avatar. */
  readonly avatar: string;

  /** Optional uploaded picture bytes. */
  readonly picture?: Uint8Array;

  /** Profile bio text. */
  readonly bio: string;

  /** Whether the principal holds `TeamEng` clearance. */
  readonly hasTeamEngClearance: boolean;

  /** Validated external `http(s)://` links. */
  readonly externalLinks: readonly ProfileExternalLink[];

  /** Loom-verified external identities. */
  readonly verifiedIdentities: readonly VerifiedExternalIdentity[];

  /** Most recent writer principal DID recorded on the profile row. */
  readonly writerPrincipalDid: string;

  /** ISO-8601 timestamp of the latest profile mutation. */
  readonly updatedAt: string;
}

/** Verbatim Common Fabric TSX source for `ProfileHome` + `profileFace`. */
export const PROFILE_HOME_PATTERN_SOURCE = `
import {
  action,
  computed,
  Default,
  handler,
  NAME,
  OwnerProtectedProfileWrite,
  pattern,
  PerSpace,
  PerUser,
  UI,
  Writable,
} from "commonfabric";

export const TRUSTED_PROFILE_HOME_SURFACE = "ProfileHome";
export const TRUSTED_PROFILE_EDIT_ACTION = "EditProfile";
export const PRIVATE_INBOX_REFUSAL_SURFACE = "PrivateInboxRefusalSurface";
export const REPLACE_REFUSED_PRIVATE_INBOX_ACTION = "ReplaceRefusedPrivateInbox";

export interface ProfileExternalLink {
  id: string;
  label: string;
  url: string;
}

export interface VerifiedExternalIdentity {
  type: string;
  value: string;
  verifiedAt: string;
}

export interface ShareInboxOffer {
  id: string;
  kind: string;
  title: string;
  resourceId: string;
  fromPrincipalDid: string;
  status: string;
  deliveredAt: string;
}

export interface ProfileHomeInput {
  principalDid: Writable<string>;
  name: OwnerProtectedProfileWrite<Writable<string | Default<string, "">>>;
  avatar: OwnerProtectedProfileWrite<Writable<string | Default<string, "">>>;
  bio: OwnerProtectedProfileWrite<Writable<string | Default<string, "">>>;
  externalLinks: OwnerProtectedProfileWrite<
    Writable<ProfileExternalLink[] | Default<ProfileExternalLink[], []>>
  >;
  verifiedIdentities: PerSpace<
    VerifiedExternalIdentity[] | Default<VerifiedExternalIdentity[], []>
  >;
  inbox: PerUser<ShareInboxOffer[] | Default<ShareInboxOffer[], []>>;
}

export interface ProfileHomeOutput {
  principalDid: string;
  name: string;
  avatar: string;
  bio: string;
  externalLinks: ProfileExternalLink[];
  verifiedIdentities: VerifiedExternalIdentity[];
}

const updateBio = handler<
  { bio: string },
  { bio: Writable<string> }
>((event, state) => {
  state.bio.set(event.bio.trim());
});

const addExternalLink = action<
  { id: string; label: string; url: string },
  void
>((event) => {
  const cleanUrl = event.url.trim();
  if (cleanUrl.startsWith("https://") || cleanUrl.startsWith("http://")) {
    externalLinks.push({
      id: event.id,
      label: event.label.trim(),
      url: cleanUrl,
    });
  }
});

export default pattern<ProfileHomeInput, ProfileHomeOutput>(({
  principalDid,
  name,
  avatar,
  bio,
  externalLinks,
  verifiedIdentities,
  inbox,
}) => {
  const verifiedBadge = computed(() =>
    verifiedIdentities.get().slice(0, 8)
  );
  const faceAvatar = computed(() => avatar.get());

  return {
    [NAME]: computed(() => \`\${name.get()} Profile\`),
    [UI]: (
      <cf-theme>
        <cf-screen
          data-ui-pattern={TRUSTED_PROFILE_HOME_SURFACE}
          data-ui-action={TRUSTED_PROFILE_EDIT_ACTION}
        >
          <cf-card>
            <cf-avatar src={faceAvatar} />
            <cf-input $value={name} />
            <cf-input $value={avatar} />
            <cf-textarea $value={bio} />
            <cf-button onClick={updateBio({ bio })}>Save Profile</cf-button>
            <cf-button onClick={addExternalLink({ id: "l1", label: "Web", url: "https://example.com" })}>
              Add Link
            </cf-button>
          </cf-card>
          <TrustedSurface id={PRIVATE_INBOX_REFUSAL_SURFACE}>
            <cf-button data-ui-action={REPLACE_REFUSED_PRIVATE_INBOX_ACTION}>
              Replace Refused Private Inbox
            </cf-button>
          </TrustedSurface>
        </cf-screen>
      </cf-theme>
    ),
    principalDid,
    name,
    avatar,
    bio,
    externalLinks,
    verifiedIdentities: verifiedBadge,
  };
});
`;

const PROFILE_REL_ID = 1;
const LINK_REL_ID = 2;
const VERIFIED_ID_REL_ID = 3;
const INBOX_REL_ID = 4;

const SLOT_PROFILE_ID = 0;
const SLOT_PRINCIPAL_DID = 1;
const SLOT_NAME = 2;
const SLOT_AVATAR = 3;
const SLOT_PICTURE = 4;
const SLOT_BIO = 5;
const SLOT_TEAM_ENG = 6;
const SLOT_WRITER_DID = 7;
const SLOT_UPDATED_AT = 8;

const LOOM_FLOOR_ATOM = cfcAtom.builtin(
  LOOM_VERIFIED_EXTERNAL_IDENTITY_INTEGRITY,
);

const PROFILE_SCHEMA: RelationSchema = {
  relationId: PROFILE_REL_ID,
  descriptorId: 1,
  name: "profiles",
  tableKind: "relation",
  primaryKeyFieldUids: [1],
  columns: [
    {
      slotId: SLOT_PROFILE_ID,
      fieldUid: 1,
      name: "profileId",
      kind: "utf8",
      nullable: false,
    },
    {
      slotId: SLOT_PRINCIPAL_DID,
      fieldUid: 2,
      name: "principalDid",
      kind: "utf8",
      nullable: false,
    },
    {
      slotId: SLOT_NAME,
      fieldUid: 3,
      name: "name",
      kind: "utf8",
      nullable: false,
    },
    {
      slotId: SLOT_AVATAR,
      fieldUid: 4,
      name: "avatar",
      kind: "utf8",
      nullable: false,
    },
    {
      slotId: SLOT_PICTURE,
      fieldUid: 5,
      name: "picture",
      kind: "bytes",
      nullable: true,
    },
    {
      slotId: SLOT_BIO,
      fieldUid: 6,
      name: "bio",
      kind: "utf8",
      nullable: false,
    },
    {
      slotId: SLOT_TEAM_ENG,
      fieldUid: 7,
      name: "hasTeamEngClearance",
      kind: "bool",
      nullable: false,
    },
    {
      slotId: SLOT_WRITER_DID,
      fieldUid: 8,
      name: "writerPrincipalDid",
      kind: "utf8",
      nullable: false,
    },
    {
      slotId: SLOT_UPDATED_AT,
      fieldUid: 9,
      name: "updatedAt",
      kind: "utf8",
      nullable: false,
    },
  ],
  skipPolicy: "forbidden",
  sharedPartitionMaxExistenceConfId: PUBLIC_CONF_ID,
  announcedAcrossSpaces: false,
  writeAuthorizedPrincipals: ["*"],
};

const LINKS_SCHEMA: RelationSchema = {
  relationId: LINK_REL_ID,
  descriptorId: 1,
  name: "externalLinks",
  tableKind: "relation",
  primaryKeyFieldUids: [10],
  columns: [
    { slotId: 0, fieldUid: 10, name: "id", kind: "utf8", nullable: false },
    {
      slotId: 1,
      fieldUid: 11,
      name: "ownerDid",
      kind: "utf8",
      nullable: false,
    },
    { slotId: 2, fieldUid: 12, name: "label", kind: "utf8", nullable: false },
    { slotId: 3, fieldUid: 13, name: "url", kind: "utf8", nullable: false },
  ],
  skipPolicy: "forbidden",
  sharedPartitionMaxExistenceConfId: PUBLIC_CONF_ID,
  announcedAcrossSpaces: false,
  writeAuthorizedPrincipals: ["*"],
};

const VERIFIED_IDS_SCHEMA: RelationSchema = {
  relationId: VERIFIED_ID_REL_ID,
  descriptorId: 1,
  name: "verifiedIdentities",
  tableKind: "relation",
  primaryKeyFieldUids: [20],
  columns: [
    { slotId: 0, fieldUid: 20, name: "id", kind: "utf8", nullable: false },
    {
      slotId: 1,
      fieldUid: 21,
      name: "ownerDid",
      kind: "utf8",
      nullable: false,
    },
    { slotId: 2, fieldUid: 22, name: "type", kind: "utf8", nullable: false },
    {
      slotId: 3,
      fieldUid: 23,
      name: "value",
      kind: "utf8",
      nullable: false,
      requiredIntegFloor: [LOOM_VERIFIED_EXTERNAL_IDENTITY_INTEGRITY],
    },
    {
      slotId: 4,
      fieldUid: 24,
      name: "verifiedAt",
      kind: "utf8",
      nullable: false,
    },
    {
      slotId: 5,
      fieldUid: 25,
      name: "issuerDid",
      kind: "utf8",
      nullable: false,
    },
  ],
  skipPolicy: "forbidden",
  sharedPartitionMaxExistenceConfId: PUBLIC_CONF_ID,
  announcedAcrossSpaces: false,
  writeAuthorizedPrincipals: ["*"],
};

const INBOX_SCHEMA: RelationSchema = {
  relationId: INBOX_REL_ID,
  descriptorId: 1,
  name: "inbox",
  tableKind: "relation",
  primaryKeyFieldUids: [30],
  columns: [
    { slotId: 0, fieldUid: 30, name: "id", kind: "utf8", nullable: false },
    { slotId: 1, fieldUid: 31, name: "kind", kind: "utf8", nullable: false },
    { slotId: 2, fieldUid: 32, name: "title", kind: "utf8", nullable: false },
    {
      slotId: 3,
      fieldUid: 33,
      name: "resourceId",
      kind: "utf8",
      nullable: false,
    },
    {
      slotId: 4,
      fieldUid: 34,
      name: "fromPrincipalDid",
      kind: "utf8",
      nullable: false,
    },
    {
      slotId: 5,
      fieldUid: 35,
      name: "toPrincipalDid",
      kind: "utf8",
      nullable: false,
    },
    { slotId: 6, fieldUid: 36, name: "status", kind: "utf8", nullable: false },
    {
      slotId: 7,
      fieldUid: 37,
      name: "deliveredAt",
      kind: "utf8",
      nullable: false,
    },
    { slotId: 8, fieldUid: 38, name: "roomId", kind: "utf8", nullable: true },
  ],
  skipPolicy: "forbidden",
  sharedPartitionMaxExistenceConfId: PUBLIC_CONF_ID,
  announcedAcrossSpaces: false,
  writeAuthorizedPrincipals: ["*"],
};

function slotStr(tuple: StoredTuple, idx: number): string {
  const v = tuple.values[idx];
  return typeof v === "string" ? v : "";
}

function slotOptStr(tuple: StoredTuple, idx: number): string | undefined {
  const v = tuple.values[idx];
  return typeof v === "string" && v.length > 0 ? v : undefined;
}

function slotOptBytes(tuple: StoredTuple, idx: number): Uint8Array | undefined {
  const v = tuple.values[idx];
  return v instanceof Uint8Array && v.byteLength > 0 ? v : undefined;
}

function slotBool(tuple: StoredTuple, idx: number): boolean {
  return tuple.values[idx] === true;
}

function slotIndexForAuthoredField(slot: ProfileAuthoredSlot): number {
  switch (slot) {
    case "name":
      return SLOT_NAME;
    case "avatar":
      return SLOT_AVATAR;
    case "picture":
      return SLOT_PICTURE;
    case "bio":
      return SLOT_BIO;
  }
}

function toOfferKind(value: string): ShareInboxOffer["kind"] {
  if (
    value === "fabrichat-room-offer" ||
    value === "piece-share" ||
    value === "topic-invite"
  ) {
    return value;
  }
  return "piece-share";
}

function toOfferStatus(value: string): ShareInboxOffer["status"] {
  if (value === "accepted" || value === "dismissed") return value;
  return "pending";
}

function makeActorContext(principal: string, nowSec: number): ActorContext {
  return {
    viewerPrincipal: principal,
    trustsFlowPrecisionVerifier: true,
    viewerEpoch: 1,
    policyEpoch: 1,
    grantEpoch: 1,
    nowSec,
  };
}

function buildEncodedTuple(input: {
  readonly relationId: RelationId;
  readonly primaryKey: string;
  readonly values: readonly ScalarValue[];
  readonly seq: number;
  readonly confId: ConfClassId;
  readonly integId: IntegRecordId;
  readonly slotIntegIds?: readonly IntegRecordId[];
  readonly header: RowLabelHeader;
  readonly writerPlanHash: string;
  readonly issuerDid?: string;
}): StoredTuple {
  const slots: TupleSlotMeta[] = input.values.map((_value, slotId) => ({
    slotId,
    confId: input.confId,
    integId: input.slotIntegIds?.[slotId] ?? input.integId,
    lastSlotWriteSeq: input.seq,
  }));
  const tuple: StoredTuple = {
    relationId: input.relationId,
    descriptorId: 1,
    primaryKey: input.primaryKey,
    createdSeq: input.seq,
    opIdx: 0,
    updatedSeq: input.seq,
    header: input.header,
    slots,
    values: input.values,
    encodedBytes: new Uint8Array(0),
    writerPlanHash: input.writerPlanHash,
    ...(input.issuerDid !== undefined ? { issuerDid: input.issuerDid } : {}),
  };
  return {
    ...tuple,
    encodedBytes: encodeBinaryTuple(tuple),
  };
}

function validateHttpUrl(rawUrl: string): string {
  const trimmed = rawUrl.trim();
  if (!trimmed.startsWith("https://") && !trimmed.startsWith("http://")) {
    throw new Error(`External link URL must use http(s)://: "${trimmed}"`);
  }
  return trimmed;
}

/**
 * Live compiled runtime workspace for `ProfileHome`, `profileFace()`, and
 * per-user `OwnerPrivate` `ShareInbox` partitions.
 */
export class CompiledProfileWorkspace {
  readonly #store: SqliteTupleStore;
  readonly #cfcEngine: SplitCfcEngine;
  readonly #wasmEngine: WasmCoreEngine;
  readonly #planBundle: PlanBundle;
  readonly #hostChrome = new TrustedSurfaceHostChrome();
  readonly #surfaceVerifier = new TrustedSurfaceVerifier();
  readonly #loomIntegId: IntegRecordId;
  readonly #listeners = new Set<(principalDid: string) => void>();
  #eventSeq = 1;
  #offerSeq = 1;
  #linkSeq = 1;
  #verifiedIdSeq = 1;
  #clockSec = 1_765_100_000;

  private constructor(
    store: SqliteTupleStore,
    cfcEngine: SplitCfcEngine,
    wasmEngine: WasmCoreEngine,
    planBundle: PlanBundle,
  ) {
    this.#store = store;
    this.#cfcEngine = cfcEngine;
    this.#wasmEngine = wasmEngine;
    this.#planBundle = planBundle;
    this.#loomIntegId = this.#cfcEngine.integTable.internRecord({
      hereditary: [
        LOOM_FLOOR_ATOM,
        LOOM_VERIFIED_EXTERNAL_IDENTITY_INTEGRITY,
      ],
      valueBound: [
        authoredByAtom(LOOM_VERIFIER_DID),
      ],
      provenance: [
        cfcAtom.hasRole(
          LOOM_VERIFIER_DID,
          store.spaceDid,
          "writer",
        ),
      ],
    });

    this.#store.registerSchema(PROFILE_SCHEMA);
    this.#store.registerSchema(LINKS_SCHEMA);
    this.#store.registerSchema(VERIFIED_IDS_SCHEMA);
    this.#store.registerSchema(INBOX_SCHEMA);
    this.#seedInitialProfiles();
  }

  /** Creates a new `CompiledProfileWorkspace` backed by SQLite + `.wasm`. */
  static async create(options?: {
    readonly spaceDid?: string;
    readonly dbPath?: string;
  }): Promise<CompiledProfileWorkspace> {
    const wasmEngine = await WasmCoreEngine.create();
    const cfcEngine = new SplitCfcEngine();
    const store = new SqliteTupleStore({
      spaceDid: options?.spaceDid ?? "did:key:space:profile-home",
      dbPath: options?.dbPath ?? ":memory:",
    });
    const planBundle = compilePatternSource({
      file: "patterns/system/profile-home/profile-home.tsx",
      sourceText: PROFILE_HOME_PATTERN_SOURCE,
      patternName: "ProfileHome",
    });
    return new CompiledProfileWorkspace(
      store,
      cfcEngine,
      wasmEngine,
      planBundle,
    );
  }

  //
  // Instance members
  //

  /** Compiled `PlanBundle` produced from `PROFILE_HOME_PATTERN_SOURCE`. */
  get planBundle(): PlanBundle {
    return this.#planBundle;
  }

  /** Backing `SqliteTupleStore` for cross-space/metrics inspection. */
  get tupleStore(): SqliteTupleStore {
    return this.#store;
  }

  /** Backing `SplitCfcEngine` for clearance and trust-gate checks. */
  get cfcEngine(): SplitCfcEngine {
    return this.#cfcEngine;
  }

  /** Releases the underlying SQLite handle cleanly. */
  close(): void {
    this.#store.close();
  }

  /** Verifies every emitted `TypedSsaFunction` using `WasmCoreEngine`. */
  verifyCompiledFunctions(): boolean {
    for (const fn of this.#planBundle.functions) {
      const verdict = this.#wasmEngine.verifyFunction(fn);
      if (!verdict.ok) return false;
    }
    return true;
  }

  /** Registers a listener fired whenever any profile is created or edited. */
  onProfileChange(listener: (principalDid: string) => void): () => void {
    this.#listeners.add(listener);
    return () => {
      this.#listeners.delete(listener);
    };
  }

  /**
   * Reads the kernel `represents-principal` integrity claim directly from the
   * stored profile tuple's `RowLabelHeader` in `SplitCfcEngine.integTable`.
   */
  profileOwnerOf(profileIdOrPrincipalDid: string): string | undefined {
    const row = this.#store.getTuple(PROFILE_REL_ID, profileIdOrPrincipalDid);
    if (!row) {
      return undefined;
    }
    return readPrincipalClaimFromInteg(
      this.#cfcEngine.integTable,
      row.header.derivedIntegId,
      "represents-principal",
    );
  }

  /**
   * Reads the kernel `authored-by` integrity claim of an individual profile
   * slot (`name`, `avatar`, `picture`, or `bio`) from `SplitCfcEngine.integTable`.
   */
  writtenPrincipalOfSlot(
    profileIdOrPrincipalDid: string,
    slot: ProfileAuthoredSlot,
  ): string | undefined {
    const row = this.#store.getTuple(PROFILE_REL_ID, profileIdOrPrincipalDid);
    if (!row) {
      return undefined;
    }
    const slotIdx = slotIndexForAuthoredField(slot);
    const meta = row.slots[slotIdx];
    if (!meta) {
      return undefined;
    }
    return readPrincipalClaimFromInteg(
      this.#cfcEngine.integTable,
      meta.integId,
      "authored-by",
    );
  }

  /**
   * Resolves a profile by `profileId` (which equals `principalDid` for a user's
   * default `#profile`), returning `undefined` until created.
   */
  wishProfile(profileIdOrPrincipalDid: string): ProfileHomeRecord | undefined {
    const row = this.#store.getTuple(PROFILE_REL_ID, profileIdOrPrincipalDid);
    if (!row) return undefined;

    const ownerPrincipalDid = slotStr(row, SLOT_PRINCIPAL_DID);
    const links = this.#store
      .scanRelation(LINKS_SCHEMA.relationId)
      .filter((t) => slotStr(t, 1) === ownerPrincipalDid)
      .map((t) => ({
        id: slotStr(t, 0),
        label: slotStr(t, 2),
        url: slotStr(t, 3),
      }));

    const verifiedIdentities = this.#store
      .scanRelation(VERIFIED_IDS_SCHEMA.relationId)
      .filter((t) => slotStr(t, 1) === ownerPrincipalDid)
      .map((t) => ({
        type: slotStr(t, 2),
        value: slotStr(t, 3),
        verifiedAt: slotStr(t, 4),
        issuerDid: slotStr(t, 5),
      }));

    const picture = slotOptBytes(row, SLOT_PICTURE);
    return {
      profileId: slotStr(row, SLOT_PROFILE_ID),
      principalDid: ownerPrincipalDid,
      name: slotStr(row, SLOT_NAME),
      avatar: slotStr(row, SLOT_AVATAR),
      ...(picture !== undefined ? { picture } : {}),
      bio: slotStr(row, SLOT_BIO),
      hasTeamEngClearance: slotBool(row, SLOT_TEAM_ENG),
      externalLinks: links,
      verifiedIdentities,
      writerPrincipalDid: slotStr(row, SLOT_WRITER_DID),
      updatedAt: slotStr(row, SLOT_UPDATED_AT),
    };
  }

  /** Lists all materialized primary and secondary profiles in key order. */
  listProfiles(options?: {
    readonly includeSecondary?: boolean;
  }): readonly ProfileHomeRecord[] {
    const out: ProfileHomeRecord[] = [];
    for (const row of this.#store.scanRelation(PROFILE_REL_ID)) {
      const profileId = slotStr(row, SLOT_PROFILE_ID);
      const ownerDid = slotStr(row, SLOT_PRINCIPAL_DID);
      if (!options?.includeSecondary && profileId !== ownerDid) {
        continue;
      }
      const profile = this.wishProfile(profileId);
      if (profile) out.push(profile);
    }
    return out;
  }

  /**
   * Computes `profileFace()` matching `patterns/system/profile-face/profile-face.ts`:
   * 1. Reads `owner = profileOwnerOf(profile)` from the `represents-principal`
   *    kernel integrity atom.
   * 2. If `picture` is non-empty and `writtenPrincipalOf(picture) === owner`,
   *    returns `{ picture }`!
   * 3. Else if `avatar` is non-blank and `writtenPrincipalOf(avatar) === owner`,
   *    returns `{ avatar }`!
   * 4. Otherwise returns `{}` (ignoring tampered/unattributed slots).
   */
  profileFace(profileIdOrPrincipalDid: string): ProfileFaceView | undefined {
    const row = this.#store.getTuple(PROFILE_REL_ID, profileIdOrPrincipalDid);
    if (!row) return undefined;

    const profileId = slotStr(row, SLOT_PROFILE_ID);
    const ownerDid = this.profileOwnerOf(profileId);
    const rawName = slotStr(row, SLOT_NAME);
    const rawAvatar = slotStr(row, SLOT_AVATAR);
    const rawPicture = slotOptBytes(row, SLOT_PICTURE);

    if (ownerDid === undefined) {
      return {
        profileId,
        principalDid: "",
        name: rawName,
        avatar: undefined,
        face: {},
        writerVerified: false,
      };
    }

    const pictureWriter = this.writtenPrincipalOfSlot(profileId, "picture");
    if (rawPicture !== undefined && pictureWriter === ownerDid) {
      return {
        profileId,
        principalDid: ownerDid,
        name: rawName,
        picture: rawPicture,
        avatar: this.writtenPrincipalOfSlot(profileId, "avatar") === ownerDid &&
            rawAvatar.trim() !== ""
          ? rawAvatar
          : undefined,
        face: { picture: rawPicture },
        writerVerified: true,
      };
    }

    const avatarWriter = this.writtenPrincipalOfSlot(profileId, "avatar");
    if (rawAvatar.trim() !== "" && avatarWriter === ownerDid) {
      return {
        profileId,
        principalDid: ownerDid,
        name: rawName,
        avatar: rawAvatar,
        face: { avatar: rawAvatar },
        writerVerified: true,
      };
    }

    return {
      profileId,
      principalDid: ownerDid,
      name: rawName,
      avatar: undefined,
      face: {},
      writerVerified: false,
    };
  }

  /** Returns whether `principalDid` holds `TeamEng` clearance. */
  hasTeamEngClearance(principalDid: string): boolean {
    const row = this.#store.getTuple(PROFILE_REL_ID, principalDid);
    return row ? slotBool(row, SLOT_TEAM_ENG) : false;
  }

  /**
   * Creates a primary (`profileId === principalDid`) or secondary (`profileId`
   * specified, e.g. `"profile:alice-alt"`) profile stamped with
   * `represents-principal(principalDid)` and per-slot `authored-by(principalDid)`.
   */
  createProfile(input: {
    readonly principalDid: string;
    readonly profileId?: string;
    readonly name: string;
    readonly avatar: string;
    readonly picture?: Uint8Array;
    readonly bio?: string;
    readonly hasTeamEngClearance?: boolean;
  }): ProfileHomeRecord {
    const cleanName = input.name.trim();
    if (cleanName.length === 0) {
      throw new Error("Profile name cannot be empty");
    }
    const profileId = (input.profileId ?? input.principalDid).trim();
    if (profileId.length === 0) {
      throw new Error("Profile ID cannot be empty");
    }
    const cleanAvatar = input.avatar.trim() || "🙂";
    const cleanBio = (input.bio ?? "").trim();
    const hasTeamEng = input.hasTeamEngClearance ?? false;
    const ownerAuthoredId = this.#internAuthoredBy(input.principalDid);
    this.#commitProfileTuple({
      profileId,
      principalDid: input.principalDid,
      name: cleanName,
      avatar: cleanAvatar,
      picture: input.picture,
      bio: cleanBio,
      hasTeamEngClearance: hasTeamEng,
      writerPrincipalDid: input.principalDid,
      actorDid: input.principalDid,
      carryRepresentsPrincipal: true,
      slotWriters: {
        name: ownerAuthoredId,
        avatar: ownerAuthoredId,
        picture: input.picture !== undefined ? ownerAuthoredId : EMPTY_INTEG_ID,
        bio: ownerAuthoredId,
      },
    });
    this.#emitChange(input.principalDid);
    return this.wishProfile(profileId)!;
  }

  /**
   * Creates an unverified profile record lacking the kernel
   * `represents-principal` integrity atom so tests can prove consumers reject
   * forged profile handles.
   */
  createForgedUnverifiedProfileForTesting(input: {
    readonly profileId: string;
    readonly claimedPrincipalDid: string;
    readonly actorDid: string;
    readonly name: string;
    readonly avatar: string;
  }): ProfileHomeRecord {
    const actorAuthoredId = this.#internAuthoredBy(input.actorDid);
    this.#commitProfileTuple({
      profileId: input.profileId,
      principalDid: input.claimedPrincipalDid,
      name: input.name.trim() || "Forged",
      avatar: input.avatar.trim() || "🕵️",
      bio: "",
      hasTeamEngClearance: false,
      writerPrincipalDid: input.actorDid,
      actorDid: input.actorDid,
      carryRepresentsPrincipal: false,
      slotWriters: {
        name: actorAuthoredId,
        avatar: actorAuthoredId,
        picture: EMPTY_INTEG_ID,
        bio: actorAuthoredId,
      },
    });
    return this.wishProfile(input.profileId)!;
  }

  /** Updates profile `name` after owner write-authorization verification. */
  setName(
    actorDid: string,
    profileIdOrOwnerDid: string,
    name: string,
    counters?: WorkCounters,
  ): ProfileHomeRecord {
    const existing = this.#requireOwnedProfileForWrite(
      actorDid,
      profileIdOrOwnerDid,
    );
    const clean = name.trim();
    if (clean.length === 0) {
      throw new Error("Profile name cannot be empty");
    }
    const prevSlots = this.#readSlotWriters(existing.profileId);
    this.#commitProfileTuple(
      {
        ...existing,
        name: clean,
        writerPrincipalDid: actorDid,
        actorDid,
        carryRepresentsPrincipal: true,
        slotWriters: {
          ...prevSlots,
          name: this.#internAuthoredBy(actorDid),
        },
      },
      counters,
    );
    this.#emitChange(existing.principalDid);
    return this.wishProfile(existing.profileId)!;
  }

  /** Updates profile `avatar` after owner write-authorization verification. */
  setAvatar(
    actorDid: string,
    profileIdOrOwnerDid: string,
    avatar: string,
    counters?: WorkCounters,
  ): ProfileHomeRecord {
    const existing = this.#requireOwnedProfileForWrite(
      actorDid,
      profileIdOrOwnerDid,
    );
    const prevSlots = this.#readSlotWriters(existing.profileId);
    this.#commitProfileTuple(
      {
        ...existing,
        avatar: avatar.trim(),
        writerPrincipalDid: actorDid,
        actorDid,
        carryRepresentsPrincipal: true,
        slotWriters: {
          ...prevSlots,
          avatar: this.#internAuthoredBy(actorDid),
        },
      },
      counters,
    );
    this.#emitChange(existing.principalDid);
    return this.wishProfile(existing.profileId)!;
  }

  /** Updates profile `picture` bytes after owner write-authorization verification. */
  setPicture(
    actorDid: string,
    profileIdOrOwnerDid: string,
    picture: Uint8Array | undefined,
    counters?: WorkCounters,
  ): ProfileHomeRecord {
    const existing = this.#requireOwnedProfileForWrite(
      actorDid,
      profileIdOrOwnerDid,
    );
    const prevSlots = this.#readSlotWriters(existing.profileId);
    this.#commitProfileTuple(
      {
        ...existing,
        picture,
        writerPrincipalDid: actorDid,
        actorDid,
        carryRepresentsPrincipal: true,
        slotWriters: {
          ...prevSlots,
          picture: picture !== undefined
            ? this.#internAuthoredBy(actorDid)
            : EMPTY_INTEG_ID,
        },
      },
      counters,
    );
    this.#emitChange(existing.principalDid);
    return this.wishProfile(existing.profileId)!;
  }

  /** Updates profile `bio` after owner write-authorization verification. */
  setBio(
    actorDid: string,
    profileIdOrOwnerDid: string,
    bio: string,
    counters?: WorkCounters,
  ): ProfileHomeRecord {
    const existing = this.#requireOwnedProfileForWrite(
      actorDid,
      profileIdOrOwnerDid,
    );
    const prevSlots = this.#readSlotWriters(existing.profileId);
    this.#commitProfileTuple(
      {
        ...existing,
        bio: bio.trim(),
        writerPrincipalDid: actorDid,
        actorDid,
        carryRepresentsPrincipal: true,
        slotWriters: {
          ...prevSlots,
          bio: this.#internAuthoredBy(actorDid),
        },
      },
      counters,
    );
    this.#emitChange(existing.principalDid);
    return this.wishProfile(existing.profileId)!;
  }

  /** Adds a validated `http(s)://` external link owned by `ownerDid`. */
  addExternalLink(
    actorDid: string,
    ownerDid: string,
    label: string,
    url: string,
  ): ProfileExternalLink {
    this.#assertOwnerWrite(actorDid, ownerDid);
    this.#requireProfile(ownerDid);
    const cleanUrl = validateHttpUrl(url);
    const cleanLabel = label.trim() || cleanUrl;
    const id = `link-${this.#linkSeq++}`;
    this.#commitLinkTuple(id, ownerDid, cleanLabel, cleanUrl, actorDid);
    this.#emitChange(ownerDid);
    return { id, label: cleanLabel, url: cleanUrl };
  }

  /** Removes an owner-protected external link. */
  removeExternalLink(
    actorDid: string,
    ownerDid: string,
    linkId: string,
  ): boolean {
    this.#assertOwnerWrite(actorDid, ownerDid);
    const tuple = this.#store.getTuple(LINK_REL_ID, linkId);
    if (!tuple || slotStr(tuple, 1) !== ownerDid) return false;
    this.#store.commitWave({
      eventId: `ev-profile-rmlink-${this.#eventSeq++}`,
      actorDid,
      timeSec: this.#clockSec++,
      partition: { kind: "space" },
      deltas: [{ relationId: LINK_REL_ID, tuple, weight: -1 }],
      stagedOutboxIntents: [],
    });
    this.#emitChange(ownerDid);
    return true;
  }

  /**
   * Attaches an external identity claim after enforcing
   * `RequiresIntegrity<..., ["cfc-loom-verified-external-identity"]>` via
   * `SplitCfcEngine.integTable.satisfiesRequiredFloor()` and
   * `SplitCfcEngine.verifyCommitAttempt()`.
   */
  addVerifiedIdentity(input: {
    readonly actorDid: string;
    readonly ownerDid: string;
    readonly type: string;
    readonly value: string;
    readonly verifiedAt?: string;
    readonly carryLoomIntegrity?: boolean;
  }): VerifiedExternalIdentity {
    this.#requireProfile(input.ownerDid);
    const cleanType = input.type.trim();
    const cleanValue = input.value.trim();
    if (cleanType.length === 0 || cleanValue.length === 0) {
      throw new Error("VerifiedExternalIdentity requires type and value");
    }

    const useLoomIntegrity = input.carryLoomIntegrity === true &&
      input.actorDid === LOOM_VERIFIER_DID;
    const writtenIntegId = useLoomIntegrity
      ? this.#loomIntegId
      : this.#internAuthoredBy(input.actorDid);

    const floorAtoms = [
      LOOM_FLOOR_ATOM,
      LOOM_VERIFIED_EXTERNAL_IDENTITY_INTEGRITY,
    ];
    if (
      !this.#cfcEngine.integTable.satisfiesRequiredFloor(
        writtenIntegId,
        floorAtoms,
      )
    ) {
      throw new Error(
        `CFC_INTEGRITY_FLOOR_UNMET: VerifiedExternalIdentity requires "${LOOM_VERIFIED_EXTERNAL_IDENTITY_INTEGRITY}" minted by Loom`,
      );
    }

    const verdict = this.#cfcEngine.verifyCommitAttempt({
      actorContext: makeActorContext(input.actorDid, this.#clockSec),
      pcConfId: PUBLIC_CONF_ID,
      pcIntegId: writtenIntegId,
      writes: [{
        relation: VERIFIED_IDS_SCHEMA,
        slotId: 3,
        writtenConfId: PUBLIC_CONF_ID,
        writtenIntegId,
        targetMaxConfId: PUBLIC_CONF_ID,
        requiredIntegFloor: [LOOM_VERIFIED_EXTERNAL_IDENTITY_INTEGRITY],
      }],
    });
    if (!verdict.permitted) {
      throw new Error(verdict.refusedReasons.join("; "));
    }

    const identity: VerifiedExternalIdentity = {
      type: cleanType,
      value: cleanValue,
      verifiedAt: input.verifiedAt ??
        new Date(this.#clockSec * 1000).toISOString(),
      issuerDid: input.actorDid,
    };
    this.#commitVerifiedIdTuple(
      `vid-${this.#verifiedIdSeq++}`,
      input.ownerDid,
      identity,
      writtenIntegId,
    );
    this.#emitChange(input.ownerDid);
    return identity;
  }

  /**
   * Simulates a forged or foreign `avatar` write; refused by
   * `OwnerProtectedProfileWrite` unless `allowTamperedRecordForFaceTest`
   * explicitly exercises `profileFace()` kernel `authored-by` verification.
   */
  attemptForeignFaceWrite(input: {
    readonly actorDid: string;
    readonly ownerDid: string;
    readonly avatar: string;
    readonly allowTamperedRecordForFaceTest?: boolean;
  }): { readonly permitted: boolean; readonly reason?: string } {
    if (!input.allowTamperedRecordForFaceTest) {
      try {
        this.#assertOwnerWrite(input.actorDid, input.ownerDid);
      } catch (err) {
        return {
          permitted: false,
          reason: err instanceof Error ? err.message : String(err),
        };
      }
    }
    const existing = this.#requireProfile(input.ownerDid);
    const prevSlots = this.#readSlotWriters(existing.profileId);
    this.#commitProfileTuple({
      ...existing,
      avatar: input.avatar,
      writerPrincipalDid: input.actorDid,
      actorDid: input.actorDid,
      carryRepresentsPrincipal: true,
      slotWriters: {
        ...prevSlots,
        avatar: this.#internAuthoredBy(input.actorDid),
      },
    });
    this.#emitChange(input.ownerDid);
    return { permitted: true };
  }

  /**
   * Simulates a foreign `picture` write so tests can verify `profileFace()`
   * ignores an unowned `picture` slot and falls back to the owner's `avatar`.
   */
  attemptForeignPictureWrite(input: {
    readonly actorDid: string;
    readonly ownerDid: string;
    readonly picture: Uint8Array;
    readonly allowTamperedRecordForFaceTest?: boolean;
  }): { readonly permitted: boolean; readonly reason?: string } {
    if (!input.allowTamperedRecordForFaceTest) {
      try {
        this.#assertOwnerWrite(input.actorDid, input.ownerDid);
      } catch (err) {
        return {
          permitted: false,
          reason: err instanceof Error ? err.message : String(err),
        };
      }
    }
    const existing = this.#requireProfile(input.ownerDid);
    const prevSlots = this.#readSlotWriters(existing.profileId);
    this.#commitProfileTuple({
      ...existing,
      picture: input.picture,
      writerPrincipalDid: input.actorDid,
      actorDid: input.actorDid,
      carryRepresentsPrincipal: true,
      slotWriters: {
        ...prevSlots,
        picture: this.#internAuthoredBy(input.actorDid),
      },
    });
    this.#emitChange(input.ownerDid);
    return { permitted: true };
  }

  /**
   * Delivers a private offer into `toPrincipalDid`'s `OwnerPrivate`
   * (`Confidential` `cfcAtom.user(toPrincipalDid)`) `ShareInbox`, enforcing
   * `fromPrincipalDid === actorPrincipal` anti-spoofing.
   */
  deliverOffer(input: {
    readonly actorPrincipalDid?: string;
    readonly fromPrincipalDid: string;
    readonly toPrincipalDid: string;
    readonly kind: ShareInboxOffer["kind"];
    readonly title: string;
    readonly resourceId: string;
    readonly roomId?: string;
  }): ShareInboxOffer {
    const actorPrincipal = input.actorPrincipalDid ?? input.fromPrincipalDid;
    if (actorPrincipal !== input.fromPrincipalDid) {
      throw new Error(
        `ShareInbox anti-spoofing: actor ${actorPrincipal} cannot claim fromPrincipalDid ${input.fromPrincipalDid}`,
      );
    }
    const id = `offer-${this.#offerSeq++}`;
    const deliveredAt = new Date(this.#clockSec * 1000).toISOString();
    const offer: ShareInboxOffer = {
      id,
      kind: input.kind,
      title: input.title,
      resourceId: input.resourceId,
      fromPrincipalDid: input.fromPrincipalDid,
      toPrincipalDid: input.toPrincipalDid,
      status: "pending",
      deliveredAt,
      ...(input.roomId !== undefined ? { roomId: input.roomId } : {}),
    };
    this.#commitInboxTuple(offer, actorPrincipal);
    return offer;
  }

  /**
   * Reads offers from `targetInboxOwnerDid ?? viewerDid`'s `OwnerPrivate`
   * partition, enforcing `SplitCfcEngine.checkBoundary()` against `viewerDid`'s
   * display ceiling (`cfcAtom.user(viewerDid)`).
   */
  listInboxOffers(
    viewerDid: string,
    options?: { readonly targetInboxOwnerDid?: string },
  ): readonly ShareInboxOffer[] {
    const targetOwnerDid = options?.targetInboxOwnerDid ?? viewerDid;
    const ownerConfId = this.#cfcEngine.confInterner.intern([
      cfcAtom.user(targetOwnerDid),
    ]);
    const boundary = this.#cfcEngine.createDisplayBoundaryProfile(viewerDid);
    const actorContext = makeActorContext(viewerDid, this.#clockSec);
    const partitionCheck = this.#cfcEngine.checkBoundary({
      exchangedConfId: ownerConfId,
      derivedIntegId: EMPTY_INTEG_ID,
      boundary,
      actorContext,
    });
    if (!partitionCheck.permitted) {
      throw new Error(
        `CFC_BOUNDARY_REFUSED: PrivateInbox for ${targetOwnerDid} is OwnerPrivate and cannot flow to ${viewerDid}`,
      );
    }

    const rows = this.#store.scanRelation(INBOX_REL_ID, {
      includeUserPartitionDid: targetOwnerDid,
    });
    const out: ShareInboxOffer[] = [];
    for (const row of rows) {
      if (slotStr(row, 5) !== targetOwnerDid) {
        continue;
      }
      const rowCheck = this.#cfcEngine.checkBoundary({
        exchangedConfId: row.header.derivedConfId,
        derivedIntegId: row.header.derivedIntegId,
        boundary,
        actorContext,
      });
      if (!rowCheck.permitted) {
        throw new Error(
          `CFC_BOUNDARY_REFUSED: PrivateInbox row ${row.primaryKey} cannot flow to ${viewerDid}`,
        );
      }
      const roomId = slotOptStr(row, 8);
      out.push({
        id: slotStr(row, 0),
        kind: toOfferKind(slotStr(row, 1)),
        title: slotStr(row, 2),
        resourceId: slotStr(row, 3),
        fromPrincipalDid: slotStr(row, 4),
        toPrincipalDid: slotStr(row, 5),
        status: toOfferStatus(slotStr(row, 6)),
        deliveredAt: slotStr(row, 7),
        ...(roomId !== undefined ? { roomId } : {}),
      });
    }
    return out;
  }

  /** Accepts an offer in `viewerDid`'s isolated `ShareInbox`. */
  acceptOffer(viewerDid: string, offerId: string): ShareInboxOffer {
    const current = this.listInboxOffers(viewerDid).find((o) =>
      o.id === offerId
    );
    if (!current) {
      throw new Error(`Inbox offer ${offerId} not found for ${viewerDid}`);
    }
    const updated: ShareInboxOffer = { ...current, status: "accepted" };
    this.#commitInboxTuple(updated, viewerDid);
    return updated;
  }

  /** Dismisses an offer in `viewerDid`'s isolated `ShareInbox`. */
  dismissOffer(viewerDid: string, offerId: string): ShareInboxOffer {
    const current = this.listInboxOffers(viewerDid).find((o) =>
      o.id === offerId
    );
    if (!current) {
      throw new Error(`Inbox offer ${offerId} not found for ${viewerDid}`);
    }
    const updated: ShareInboxOffer = { ...current, status: "dismissed" };
    this.#commitInboxTuple(updated, viewerDid);
    return updated;
  }

  /**
   * Replaces a refused `PrivateInbox` for `actorDid` only when attested by the
   * reviewed `PrivateInboxRefusalSurface` / `ReplaceRefusedPrivateInbox`
   * `<TrustedSurface>`.
   */
  replaceRefusedPrivateInbox(input: {
    readonly actorDid: string;
    readonly gesture?: TrustedProfileGestureOverride;
  }): { readonly replaced: boolean; readonly verificationLatencyUs: number } {
    const verificationLatencyUs = this.#verifyReviewedSurfaceGesture({
      actorDid: input.actorDid,
      expectedSurfaceId: PRIVATE_INBOX_REFUSAL_SURFACE,
      expectedActionId: REPLACE_REFUSED_PRIVATE_INBOX_ACTION,
      guardScope: "user",
      override: input.gesture,
    });
    const existingRows = this.#store
      .scanRelation(INBOX_REL_ID, {
        includeUserPartitionDid: input.actorDid,
      })
      .filter((t) => slotStr(t, 5) === input.actorDid);
    if (existingRows.length > 0) {
      this.#store.commitWave({
        eventId: `ev-inbox-replace-${this.#eventSeq++}`,
        actorDid: input.actorDid,
        timeSec: this.#clockSec++,
        partition: { kind: "user", ownerDid: input.actorDid },
        deltas: existingRows.map((tuple) => ({
          relationId: INBOX_REL_ID,
          tuple,
          weight: -1,
        })),
        stagedOutboxIntents: [],
      });
    }
    return { replaced: true, verificationLatencyUs };
  }

  /** Attests an owner profile edit via `TrustedSurfaceHostChrome` & `Verifier`. */
  verifyOwnerEditGesture(
    actorDid: string,
    ownerDid: string,
    gesture?: TrustedProfileGestureOverride,
  ): {
    readonly ok: boolean;
    readonly elapsedUs: number;
  } {
    this.#assertOwnerWrite(actorDid, ownerDid);
    const elapsedUs = this.#verifyReviewedSurfaceGesture({
      actorDid,
      expectedSurfaceId: TRUSTED_PROFILE_HOME_SURFACE,
      expectedActionId: TRUSTED_PROFILE_EDIT_ACTION,
      guardScope: "user",
      override: gesture,
    });
    return { ok: true, elapsedUs };
  }

  #verifyReviewedSurfaceGesture(input: {
    readonly actorDid: string;
    readonly expectedSurfaceId: string;
    readonly expectedActionId: string;
    readonly guardScope: "space" | "user" | "session";
    readonly override?: TrustedProfileGestureOverride;
  }): number {
    const ov = input.override;
    if (ov?.bypassTrustedSurface) {
      throw new TrustedSurfacePolicyError(
        `Unreviewed write refused: ${input.expectedSurfaceId}/${input.expectedActionId} requires a <TrustedSurface> attestation`,
      );
    }
    const actualSurfaceId = ov?.surfaceId ?? input.expectedSurfaceId;
    const actualActionId = ov?.actionId ?? input.expectedActionId;
    if (
      actualSurfaceId !== input.expectedSurfaceId ||
      actualActionId !== input.expectedActionId
    ) {
      throw new TrustedSurfacePolicyError(
        `TrustedSurface mismatch: expected ${input.expectedSurfaceId}/${input.expectedActionId}, received ${actualSurfaceId}/${actualActionId}`,
      );
    }

    const nowSec = this.#clockSec++;
    const renderSeq = this.#store.headSeq();
    const attestation = this.#hostChrome.renderAndAttest({
      planHash: ov?.planHash ?? this.#planBundle.planHash,
      surfaceId: actualSurfaceId,
      sourceState: ov?.sourceState ?? "confirmed",
      guardScope: ov?.guardScope ?? input.guardScope,
      containsIframe: ov?.containsIframe ?? false,
      visualState: {
        chromeMode: ov?.visualState?.chromeMode ?? "inline-action",
        isTrusted: ov?.visualState?.isTrusted ?? true,
        dwellMs: ov?.visualState?.dwellMs ?? 420,
        opacity: ov?.visualState?.opacity ?? 1,
        hasAncestorTransformOrFilter:
          ov?.visualState?.hasAncestorTransformOrFilter ?? false,
        boundingRectStationary: ov?.visualState?.boundingRectStationary ?? true,
      },
      renderSeq,
      gestureTimeSec: nowSec,
      actorDid: input.actorDid,
      policyEpoch: 1,
      grantEpoch: 1,
      gestureNonce: ov?.gestureNonce ?? `nonce-profile-${this.#eventSeq++}`,
      disclosedSlots: [],
    });
    const result = this.#surfaceVerifier.verifyGestureAtHead({
      attestation,
      store: this.#store,
      endorsedPlanHashes: new Set([this.#planBundle.planHash]),
      livePolicyEpoch: 1,
      liveGrantEpoch: 1,
      commitTimeSec: nowSec + 1,
    });
    return result.verificationLatencyUs;
  }

  #internAuthoredBy(principalDid: string): IntegRecordId {
    return this.#cfcEngine.integTable.internRecord({
      valueBound: [authoredByAtom(principalDid)],
    });
  }

  #internRepresentsPrincipal(principalDid: string): IntegRecordId {
    return this.#cfcEngine.integTable.internRecord({
      valueBound: [representsPrincipalAtom(principalDid)],
    });
  }

  #readSlotWriters(profileId: string): {
    readonly name: IntegRecordId;
    readonly avatar: IntegRecordId;
    readonly picture: IntegRecordId;
    readonly bio: IntegRecordId;
  } {
    const row = this.#store.getTuple(PROFILE_REL_ID, profileId);
    if (!row) {
      return {
        name: EMPTY_INTEG_ID,
        avatar: EMPTY_INTEG_ID,
        picture: EMPTY_INTEG_ID,
        bio: EMPTY_INTEG_ID,
      };
    }
    return {
      name: row.slots[SLOT_NAME]?.integId ?? EMPTY_INTEG_ID,
      avatar: row.slots[SLOT_AVATAR]?.integId ?? EMPTY_INTEG_ID,
      picture: row.slots[SLOT_PICTURE]?.integId ?? EMPTY_INTEG_ID,
      bio: row.slots[SLOT_BIO]?.integId ?? EMPTY_INTEG_ID,
    };
  }

  #requireOwnedProfileForWrite(
    actorDid: string,
    profileIdOrOwnerDid: string,
  ): ProfileHomeRecord {
    const existing = this.wishProfile(profileIdOrOwnerDid);
    const expectedOwner = existing?.principalDid ?? profileIdOrOwnerDid;
    this.#assertOwnerWrite(actorDid, expectedOwner);
    if (!existing) {
      throw new Error(`No ProfileHome exists for ${profileIdOrOwnerDid}`);
    }
    const kernelOwner = this.profileOwnerOf(existing.profileId);
    if (kernelOwner !== actorDid) {
      throw new Error(
        `OwnerProtectedProfileWrite: profile ${existing.profileId} represents ${
          kernelOwner ?? "unverified"
        }, not ${actorDid}`,
      );
    }
    return existing;
  }

  #assertOwnerWrite(actorDid: string, ownerDid: string): void {
    if (actorDid !== ownerDid) {
      throw new Error(
        `OwnerProtectedProfileWrite: principal ${actorDid} cannot mutate ${ownerDid}'s profile`,
      );
    }
    const actorCtx = makeActorContext(actorDid, this.#clockSec);
    const authoredIntegId = this.#internAuthoredBy(actorDid);
    const verdict = this.#cfcEngine.verifyCommitAttempt({
      actorContext: actorCtx,
      pcConfId: PUBLIC_CONF_ID,
      pcIntegId: authoredIntegId,
      writes: [{
        relation: PROFILE_SCHEMA,
        slotId: SLOT_NAME,
        writtenConfId: PUBLIC_CONF_ID,
        writtenIntegId: authoredIntegId,
        targetMaxConfId: PUBLIC_CONF_ID,
      }],
    });
    if (!verdict.permitted) {
      throw new Error(verdict.refusedReasons.join("; "));
    }
  }

  #requireProfile(profileIdOrOwnerDid: string): ProfileHomeRecord {
    const profile = this.wishProfile(profileIdOrOwnerDid);
    if (!profile) {
      throw new Error(`No ProfileHome exists for ${profileIdOrOwnerDid}`);
    }
    return profile;
  }

  #emitChange(principalDid: string): void {
    for (const listener of this.#listeners) {
      listener(principalDid);
    }
  }

  #commitProfileTuple(
    input: {
      readonly profileId: string;
      readonly principalDid: string;
      readonly name: string;
      readonly avatar: string;
      readonly picture?: Uint8Array;
      readonly bio: string;
      readonly hasTeamEngClearance: boolean;
      readonly writerPrincipalDid: string;
      readonly actorDid: string;
      readonly carryRepresentsPrincipal: boolean;
      readonly slotWriters: {
        readonly name: IntegRecordId;
        readonly avatar: IntegRecordId;
        readonly picture: IntegRecordId;
        readonly bio: IntegRecordId;
      };
    },
    counters?: WorkCounters,
  ): void {
    const updatedAt = new Date(this.#clockSec * 1000).toISOString();
    const rowIntegId = input.carryRepresentsPrincipal
      ? this.#internRepresentsPrincipal(input.principalDid)
      : EMPTY_INTEG_ID;
    const actorAuthoredId = this.#internAuthoredBy(input.actorDid);
    const values: readonly ScalarValue[] = [
      input.profileId,
      input.principalDid,
      input.name,
      input.avatar,
      input.picture ?? null,
      input.bio,
      input.hasTeamEngClearance,
      input.writerPrincipalDid,
      updatedAt,
    ];
    const slotIntegIds: readonly IntegRecordId[] = [
      rowIntegId,
      rowIntegId,
      input.slotWriters.name,
      input.slotWriters.avatar,
      input.slotWriters.picture,
      input.slotWriters.bio,
      actorAuthoredId,
      actorAuthoredId,
      actorAuthoredId,
    ];
    const header = createRowLabelHeader({
      declaredConfId: PUBLIC_CONF_ID,
      declaredIntegId: rowIntegId,
      derivedConfId: PUBLIC_CONF_ID,
      derivedIntegId: rowIntegId,
      shapeConfId: PUBLIC_CONF_ID,
      linkCarriedConfId: PUBLIC_CONF_ID,
    });
    const fullTuple = buildEncodedTuple({
      relationId: PROFILE_REL_ID,
      primaryKey: input.profileId,
      values,
      seq: this.#store.headSeq() + 1,
      confId: PUBLIC_CONF_ID,
      integId: rowIntegId,
      slotIntegIds,
      header,
      writerPlanHash: this.#planBundle.planHash,
      issuerDid: input.actorDid,
    });
    const existing = this.#store.getTuple(PROFILE_REL_ID, input.profileId);
    const deltas: ZSetDelta[] = existing
      ? [
        { relationId: PROFILE_REL_ID, tuple: existing, weight: -1 },
        { relationId: PROFILE_REL_ID, tuple: fullTuple, weight: 1 },
      ]
      : [{ relationId: PROFILE_REL_ID, tuple: fullTuple, weight: 1 }];

    this.#store.commitWave(
      {
        eventId: `ev-profile-${this.#eventSeq++}`,
        actorDid: input.actorDid,
        timeSec: this.#clockSec++,
        partition: { kind: "space" },
        deltas,
        stagedOutboxIntents: [],
      },
      counters ?? createWorkCounters(),
    );
  }

  #commitLinkTuple(
    id: string,
    ownerDid: string,
    label: string,
    url: string,
    actorDid: string,
  ): void {
    const authoredIntegId = this.#internAuthoredBy(actorDid);
    const values = [id, ownerDid, label, url];
    const header = createRowLabelHeader({
      declaredConfId: PUBLIC_CONF_ID,
      declaredIntegId: authoredIntegId,
      derivedIntegId: authoredIntegId,
      derivedConfId: PUBLIC_CONF_ID,
      shapeConfId: PUBLIC_CONF_ID,
      linkCarriedConfId: PUBLIC_CONF_ID,
    });
    const fullTuple = buildEncodedTuple({
      relationId: LINK_REL_ID,
      primaryKey: id,
      values,
      seq: this.#store.headSeq() + 1,
      confId: PUBLIC_CONF_ID,
      integId: authoredIntegId,
      header,
      writerPlanHash: this.#planBundle.planHash,
      issuerDid: actorDid,
    });
    this.#store.commitWave({
      eventId: `ev-profile-link-${this.#eventSeq++}`,
      actorDid,
      timeSec: this.#clockSec++,
      partition: { kind: "space" },
      deltas: [{
        relationId: LINK_REL_ID,
        tuple: fullTuple,
        weight: 1,
      }],
      stagedOutboxIntents: [],
    });
  }

  #commitVerifiedIdTuple(
    id: string,
    ownerDid: string,
    identity: VerifiedExternalIdentity,
    integId: IntegRecordId,
  ): void {
    const values = [
      id,
      ownerDid,
      identity.type,
      identity.value,
      identity.verifiedAt,
      identity.issuerDid,
    ];
    const header = createRowLabelHeader({
      declaredConfId: PUBLIC_CONF_ID,
      declaredIntegId: integId,
      derivedConfId: PUBLIC_CONF_ID,
      derivedIntegId: integId,
      shapeConfId: PUBLIC_CONF_ID,
      linkCarriedConfId: PUBLIC_CONF_ID,
    });
    const fullTuple = buildEncodedTuple({
      relationId: VERIFIED_ID_REL_ID,
      primaryKey: id,
      values,
      seq: this.#store.headSeq() + 1,
      confId: PUBLIC_CONF_ID,
      integId,
      header,
      writerPlanHash: this.#planBundle.planHash,
      issuerDid: identity.issuerDid,
    });
    this.#store.commitWave({
      eventId: `ev-profile-vid-${this.#eventSeq++}`,
      actorDid: identity.issuerDid,
      timeSec: this.#clockSec++,
      partition: { kind: "space" },
      deltas: [{
        relationId: VERIFIED_ID_REL_ID,
        tuple: fullTuple,
        weight: 1,
      }],
      stagedOutboxIntents: [],
    });
  }

  #commitInboxTuple(offer: ShareInboxOffer, actorDid: string): void {
    const ownerConfId = this.#cfcEngine.confInterner.intern([
      cfcAtom.user(offer.toPrincipalDid),
    ]);
    const authoredIntegId = this.#internAuthoredBy(actorDid);
    const values = [
      offer.id,
      offer.kind,
      offer.title,
      offer.resourceId,
      offer.fromPrincipalDid,
      offer.toPrincipalDid,
      offer.status,
      offer.deliveredAt,
      offer.roomId ?? "",
    ];
    const header = createRowLabelHeader({
      declaredConfId: ownerConfId,
      declaredIntegId: authoredIntegId,
      derivedConfId: ownerConfId,
      derivedIntegId: authoredIntegId,
      shapeConfId: ownerConfId,
      linkCarriedConfId: PUBLIC_CONF_ID,
    });
    const fullTuple = buildEncodedTuple({
      relationId: INBOX_REL_ID,
      primaryKey: offer.id,
      values,
      seq: this.#store.userHeadSeq(offer.toPrincipalDid) + 1,
      confId: ownerConfId,
      integId: authoredIntegId,
      header,
      writerPlanHash: this.#planBundle.planHash,
      issuerDid: actorDid,
    });
    const existing = this.#store.getTuple(INBOX_REL_ID, offer.id, {
      userPartitionDid: offer.toPrincipalDid,
    });
    const deltas: ZSetDelta[] = existing
      ? [
        { relationId: INBOX_REL_ID, tuple: existing, weight: -1 },
        { relationId: INBOX_REL_ID, tuple: fullTuple, weight: 1 },
      ]
      : [{ relationId: INBOX_REL_ID, tuple: fullTuple, weight: 1 }];

    this.#store.commitWave({
      eventId: `ev-inbox-${this.#eventSeq++}`,
      actorDid,
      timeSec: this.#clockSec++,
      partition: { kind: "user", ownerDid: offer.toPrincipalDid },
      deltas,
      stagedOutboxIntents: [],
    });
  }

  #seedInitialProfiles(): void {
    this.createProfile({
      principalDid: ALICE_DID,
      name: "Alice Chen",
      avatar: "🧑‍🔬",
      bio: "Runtime & CFC verification · building Common Fabric",
      hasTeamEngClearance: true,
    });
    this.#commitLinkTuple(
      `link-${this.#linkSeq++}`,
      ALICE_DID,
      "GitHub",
      "https://github.com/alicechen",
      ALICE_DID,
    );
    this.addVerifiedIdentity({
      actorDid: LOOM_VERIFIER_DID,
      ownerDid: ALICE_DID,
      type: "github.login",
      value: "@alicechen",
      verifiedAt: "2026-12-01T18:00:00Z",
      carryLoomIntegrity: true,
    });

    this.createProfile({
      principalDid: BOB_DID,
      name: "Bob Rivera",
      avatar: "🧑‍🍳",
      bio: "Patterns, Cozy Lunch Poll host & Topics gardener",
      hasTeamEngClearance: true,
    });
    this.#commitLinkTuple(
      `link-${this.#linkSeq++}`,
      BOB_DID,
      "Site",
      "https://bob.example",
      BOB_DID,
    );
    this.addVerifiedIdentity({
      actorDid: LOOM_VERIFIER_DID,
      ownerDid: BOB_DID,
      type: "github.login",
      value: "@bobrivera",
      verifiedAt: "2026-12-02T19:00:00Z",
      carryLoomIntegrity: true,
    });

    this.createProfile({
      principalDid: CHARLIE_DID,
      name: "Charlie Kim",
      avatar: "🎨",
      bio: "Design systems & cf-* Lit components",
      hasTeamEngClearance: false,
    });
  }
}
