// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/**
 * A profile: the name and picture a principal shows to others, as the root of
 * a space of its own. The space's owners grant `everyone` the `reader` role
 * to make it public and revoke that entry to make it private, through the
 * shell's own member controls or `cf grant`: `cf-space-act` takes a
 * principal, not `everyone`.
 */

import {
  type BlobRef,
  type Confidential,
  type CurrentPrincipal,
  type Default,
  handler,
  myRole,
  pattern,
  type PatternState,
  type PerSession,
  type Principal,
  principalOf,
  type RepresentsCurrentUser,
  type RequiresOwner,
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

/** The core stamps `principal` with the writer's own principal, or refuses. */
interface Stored {
  principal: RepresentsCurrentUser<Principal>;
  displayName: string;
  picture?: BlobRef;
}

/** Confidential to the session's own principal, as Home's drafts are. */
type Private<T> = Confidential<
  T,
  readonly [{
    type: "https://commonfabric.org/cfc/atom/User";
    subject: CurrentPrincipal;
  }]
>;

interface ProfileState {
  records: Default<Stored[], []>;
  draft: PerSession<Private<Default<string, "">>>;
}

type Records = Pick<ProfileState, "records">;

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

const editDraft = handler<
  { detail: { value: string } },
  Pick<ProfileState, "draft">
>(({ detail }, state) => {
  state.draft = detail.value;
});

/** One profile per space. Only a record its own principal wrote is shown. */
export const Profile = pattern(
  (state: PatternState<ProfileState>, { viewer }) => {
    const me = viewer;
    const record = current(state.records);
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
            </div>
          )}
        </section>
      ),
    };
  },
);

export default Profile;
