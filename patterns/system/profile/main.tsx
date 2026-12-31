// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/**
 * A profile shows a principal's name, picture, and external identities in
 * a space of its own. The space's owners grant `everyone` the `reader` role
 * to make it public and revoke that entry to make it private.
 */

import {
  type AuthoredForCurrentUser,
  type BlobRef,
  type Default,
  handler,
  type MaxConfidentiality,
  members,
  myRole,
  pattern,
  type PatternState,
  type PerSession,
  type Principal,
  principalOf,
  type RepresentsCurrentUser,
  type RequiresOwner,
  space,
  UI,
} from "@commonfabric/pattern-language";

/** What a profile says about the principal it names (LANG-135). */
export interface ProfileRecord {
  principal: Principal;
  displayName: string;
  picture?: BlobRef;
}

/** A space that shows a profile reads this export through a reference. */
export interface ProfileView {
  profile?: ProfileRecord;
}

/**
 * An external account claim published by a space owner. The label identifies
 * the publisher. The owner supplies the account and verification time, and
 * the external service supplies no evidence.
 */
export interface VerifiedIdentityRecord {
  /** The principal that published the identity. */
  principal: Principal;

  /** Lowercase identifier for the service or address type. */
  type: string;

  /** The address or handle in the connector's canonical form. */
  value: string;

  /**
   * The verification time reported by the publisher, in the strict RFC 3339
   * subset `YYYY-MM-DDTHH:MM:SS(.f{1,9})?(Z|±HH:MM)` (uppercase `T`/`Z`,
   * seconds `00`–`59`).
   */
  verifiedAt: string;
}

/** The core stamps the publisher on each external identity independently. */
interface StoredVerifiedIdentity {
  principal: RepresentsCurrentUser<Principal>;
  type: string;
  value: string;
  /** The time of publication carries authorship where the writer recorded it. */
  publishedAt?: AuthoredForCurrentUser<number>;
  verifiedAt: string;
}

/** The core stamps `principal` with the writer's own principal, or refuses. */
interface Stored {
  principal: RepresentsCurrentUser<Principal>;
  displayName: string;
  picture?: BlobRef;
}

interface ProfileState {
  records: MaxConfidentiality<Default<Stored[], []>, readonly []>;
  draft: PerSession<Default<string, "">>;
  verifiedIdentities: MaxConfidentiality<
    Default<StoredVerifiedIdentity[], []>,
    readonly []
  >;
}

type Records = Pick<ProfileState, "records">;

/** The only collection the identity verbs can change. */
type Identities = Pick<ProfileState, "verifiedIdentities">;

/** The record whose label attests the principal it names, if any. */
function current(records: Stored[]): Stored | undefined {
  return records.find((r) =>
    principalOf(r.principal, "represents-principal") === r.principal
  );
}

/** Replaces the one record with the owner's name, keeping the picture. */
const rename = handler<RequiresOwner<{ displayName: string }>, Records>(
  ({ displayName }, state, { issuer }) => {
    const name = displayName.trim();
    if (name === "") throw new Error("Enter a name.");
    const old = current(state.records);
    const picture = old === undefined ? undefined : old.picture;
    if (old !== undefined) state.records.remove(old);
    state.records.push({ principal: issuer, displayName: name, picture });
  },
);

/** Takes the first image the file control stored in this space. */
const setPicture = handler<
  RequiresOwner<{ files: { name: string; file: BlobRef }[] }>,
  Records
>(({ files }, state, { issuer }) => {
  const record = current(state.records);
  const image = files.find((entry) => entry.file.type.startsWith("image/"));
  if (record === undefined) throw new Error("Enter a name first.");
  if (image === undefined) throw new Error("Choose an image.");
  const name = record.displayName;
  state.records.remove(record);
  state.records.push({
    principal: issuer,
    displayName: name,
    picture: image.file,
  });
});

const clearPicture = handler<RequiresOwner<void>, Records>(
  (_, state, { issuer }) => {
    const record = current(state.records);
    if (record === undefined) return;
    const name = record.displayName;
    state.records.remove(record);
    state.records.push({ principal: issuer, displayName: name });
  },
);

/** Rejects ambiguous keys before either verb looks up an identity. */
function validateIdentity(type: string, value: string): void {
  if (type.trim() === "" || type !== type.trim().toLowerCase()) {
    throw new Error(
      "Enter a lowercase identity type without surrounding spaces.",
    );
  }
  if (value.trim() === "" || value !== value.trim()) {
    throw new Error("Enter an identity value without surrounding spaces.");
  }
}

/** Requires an explicit offset and at most nine fractional second digits. */
function validateVerifiedAt(verifiedAt: string): void {
  const validFormat =
    /^[0-9]{4}-(0[1-9]|1[0-2])-[0-9]{2}T([01][0-9]|2[0-3]):[0-5][0-9]:[0-5][0-9](\.[0-9]{1,9})?(Z|[+-]([01][0-9]|2[0-3]):[0-5][0-9])$/
      .test(verifiedAt);
  if (!validFormat) throw new Error("Enter a valid RFC 3339 timestamp.");

  const year = Number(verifiedAt.slice(0, 4));
  const month = Number(verifiedAt.slice(5, 7));
  const day = Number(verifiedAt.slice(8, 10));
  const leap = (year % 4 === 0 && year % 100 !== 0) || year % 400 === 0;
  const short = month === 4 || month === 6 || month === 9 || month === 11;
  const lastDay = month === 2 ? (leap ? 29 : 28) : (short ? 30 : 31);
  if (day < 1 || day > lastDay) {
    throw new Error("Enter a valid RFC 3339 timestamp.");
  }
}

/**
 * Checks the canonical key and RFC 3339 time before replacing only the
 * publishing owner's attested copy of this identity.
 */
const publishVerifiedIdentity = handler<
  RequiresOwner<{ type: string; value: string; verifiedAt: string }>,
  Identities
>(({ type, value, verifiedAt }, state, { issuer, time }) => {
  validateIdentity(type, value);
  validateVerifiedAt(verifiedAt);
  for (const r of state.verifiedIdentities.slice()) {
    if (
      r.type === type && r.value === value && r.principal === issuer &&
      principalOf(r.principal, "represents-principal") === r.principal
    ) state.verifiedIdentities.remove(r);
  }
  state.verifiedIdentities.push({
    principal: issuer,
    type,
    value,
    verifiedAt,
    publishedAt: time,
  });
});

/** Revokes only the calling owner's attested rows for this canonical key. */
const revokeVerifiedIdentity = handler<
  RequiresOwner<{ type: string; value: string }>,
  Identities
>(({ type, value }, state, { issuer }) => {
  validateIdentity(type, value);
  for (const r of state.verifiedIdentities.slice()) {
    if (
      r.type === type && r.value === value && r.principal === issuer &&
      principalOf(r.principal, "represents-principal") === r.principal
    ) state.verifiedIdentities.remove(r);
  }
});

const editDraft = handler<
  { detail: { value: string } },
  Pick<ProfileState, "draft">
>(({ detail }, state) => {
  state.draft = detail.value;
});

const publish = handler<RequiresOwner<void>, Records>(() => {
  space().give("everyone", "reader");
});

const restrict = handler<RequiresOwner<void>, Records>(() => {
  space().take("everyone");
});

/**
 * Shows only identities published by the principal the profile names.
 * An unnamed profile exposes none. The UI lists identities read-only.
 * Both identity verbs require the owner role through `RequiresOwner`.
 */
export const Profile = pattern(
  (state: PatternState<ProfileState>, { viewer }) => {
    const share = {
      act: "give",
      subject: "everyone",
      role: "reader",
      space: "here",
    } as const;
    const hide = { act: "take", subject: "everyone", space: "here" } as const;
    const me = viewer;
    const record = current(state.records);
    const published = state
      .verifiedIdentities
      .filter((r) =>
        record !== undefined &&
        principalOf(r.principal, "represents-principal") === r.principal &&
        r.principal === record.principal
      );
    const verifiedIdentities = published.map((r): VerifiedIdentityRecord => ({
      principal: r.principal,
      type: r.type,
      value: r.value,
      verifiedAt: r.verifiedAt,
    }));
    const save = rename(state);
    const owner = myRole() === "owner";
    return {
      profile: record === undefined ? undefined : {
        principal: record.principal,
        displayName: record.displayName,
        picture: record.picture,
      },

      /** Whether the profile names the viewer. */
      mine: record !== undefined && record.principal === me,

      rename: save,
      setPicture: setPicture(state),
      clearPicture: clearPicture(state),
      verifiedIdentities,
      publishVerifiedIdentity: publishVerifiedIdentity(state),
      revokeVerifiedIdentity: revokeVerifiedIdentity(state),
      [UI]: (
        <section>
          {record === undefined
            ? <p>No profile yet.</p>
            : (
              <cf-hstack align="center" gap="2">
                {record.picture === undefined
                  ? <cf-avatar name={record.displayName} />
                  : <img src={record.picture} alt={record.displayName} />}
                <strong>{record.displayName}</strong>
                <cf-principal value={record.principal} />
              </cf-hstack>
            )}
          {verifiedIdentities.length > 0 && (
            <ul aria-label="External identities">
              {published.map((identity) => (
                <li>
                  <strong style="display:inline-block">{identity.type}</strong>
                  {" "}
                  <span style="display:inline-block">{identity.value}</span>
                  {" "}
                  entered by {identity.publishedAt === undefined
                    ? <cf-principal value={identity.principal} />
                    : (
                      <cf-author
                        role="note"
                        aria-label="Entered by"
                        $value={identity.publishedAt}
                      />
                    )}
                </li>
              ))}
            </ul>
          )}
          {owner && (
            <div>
              <cf-input
                aria-label="Profile name"
                placeholder="Name others see"
                value={state.draft}
                oncf-input={editDraft(state)}
              />
              <button
                type="button"
                onClick={() => save({ displayName: state.draft })}
              >
                Save name
              </button>
              <cf-file oncf-files={setPicture(state)} />
              <div>
                {members().some((m) =>
                    m.subject === undefined && m.group === undefined &&
                    (m.role === "reader" || m.role === "writer")
                  )
                  ? (
                    <div>
                      <span>Public profile</span>{" "}
                      <button
                        type="button"
                        data-ui-pattern="Profile"
                        data-ui-event-integrity="Profile"
                        data-ui-action="Restrict"
                        discloses={[hide]}
                        onClick={restrict(state)}
                      >
                        <cf-access value={hide} />
                      </button>
                    </div>
                  )
                  : (
                    <div>
                      <span>Private profile</span>{" "}
                      <button
                        type="button"
                        data-ui-pattern="Profile"
                        data-ui-event-integrity="Profile"
                        data-ui-action="Publish"
                        discloses={[share]}
                        onClick={publish(state)}
                      >
                        <cf-access value={share} />
                      </button>
                    </div>
                  )}
              </div>
            </div>
          )}
        </section>
      ),
    };
  },
);

export default Profile;
