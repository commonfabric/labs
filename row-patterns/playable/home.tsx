import {
  handler,
  pattern,
  type PerSpace,
  type PerUser,
  type Statement,
  UI,
  type Verb,
  type Writable,
} from "@commonfabric/pattern-language";
import {
  compareRowKeys,
  compareText,
  compositeKey,
  type LocalRelation,
  requestId,
  require,
  rowKey,
  seedRows,
  submit,
  template,
} from "@commonfabric/pattern-language/prototype";

interface Room {
  title: string;
}

interface Profile {
  name: string;
  bio: string;
}

interface ProfileSelection {
  profileId: string;
}

interface ProfileEdit {
  profileId: string;
  name: string;
  bio: string;
}

interface NamedProfile extends Statement {
  profileId: string;
  name: string;
  bio: string;
}

interface Activation {
  roomId: string;
}

type RoomTitle = Activation & Room;

interface PersonalRoom extends Statement {
  title: string;
  id: string;
}

interface Favorite extends Statement {
  roomId: string;
  shared: boolean;
}

interface Home {
  rooms: PerSpace<LocalRelation<Room, "owner">>;
  profiles: PerUser<Writable<Profile | null>>;
  namedProfiles: PerUser<LocalRelation<NamedProfile, "issuer", "issuer">>;
  selectedProfiles: PerUser<Writable<ProfileSelection | null>>;
  activations: PerUser<Writable<Activation | null>>;
  privateRooms: PerUser<LocalRelation<PersonalRoom, "issuer", "issuer">>;
  favorites: PerUser<LocalRelation<Favorite, "issuer", "issuer">>;
}

interface RoomCard {
  $key: string;
  title: string;
  sharedRoom?: boolean;
}

type ProfileCard = Profile & { $key: string };

interface Visible {
  rooms: RoomCard[];
  activeRoom: string | null;
  profile: Profile | null;
  namedProfiles: ProfileCard[];
  selectedProfile: string | null;
  privateRooms: RoomCard[];
  favorites: (RoomCard & { shared: boolean })[];
}

interface Verbs {
  editProfile: Verb<Profile>;
  createProfile: Verb<Profile>;
  selectProfile: Verb<ProfileSelection>;
  editNamedProfile: Verb<ProfileEdit>;
  activateRoom: Verb<Activation>;
  addRoom: Verb<Room>;
  renameRoom: Verb<RoomTitle>;
  addFavorite: Verb<Activation>;
  removeFavorite: Verb<Activation>;
}

type Output = Visible & Verbs & { [UI]: unknown };

export const initial = seedRows({ rooms: { general: { title: "General" } } });

const edit = handler<Profile, Pick<Home, "profiles">>(
  (event, { profiles }) => {
    const name = event.name.trim();
    require(name !== "");
    profiles.set({ name: name, bio: event.bio });
  },
);

const createProfile = handler<Profile, Pick<Home, "namedProfiles">>(
  (event, { namedProfiles }, { issuer }) => {
    const name = event.name.trim();
    require(name !== "");
    namedProfiles.putKey(compositeKey(issuer, requestId()), {
      profileId: requestId(),
      name: name,
      bio: event.bio,
    });
  },
);

const selectProfile = handler<
  ProfileSelection,
  Pick<Home, "namedProfiles" | "selectedProfiles">
>(
  (event, { namedProfiles, selectedProfiles }, { issuer }) => {
    require(
      event.profileId === "" ||
        namedProfiles.hasKey(compositeKey(issuer, event.profileId)),
    );
    selectedProfiles.set({ profileId: event.profileId });
  },
);

const editNamedProfile = handler<ProfileEdit, Pick<Home, "namedProfiles">>(
  (event, { namedProfiles }, { issuer }) => {
    const key = compositeKey(issuer, event.profileId);
    require(namedProfiles.hasKey(key));
    const name = event.name.trim();
    require(name !== "");
    namedProfiles.putKey(key, {
      profileId: event.profileId,
      name: name,
      bio: event.bio,
    });
  },
);

const activate = handler<
  Activation,
  Pick<Home, "rooms" | "privateRooms" | "activations">
>(
  (event, { rooms, privateRooms, activations }, { issuer }) => {
    require(
      rooms.hasKey(event.roomId) ||
        privateRooms.hasKey(compositeKey(issuer, event.roomId)),
    );
    activations.set({ roomId: event.roomId });
  },
);

const add = handler<Room, Pick<Home, "rooms" | "privateRooms">>(
  (event, { rooms, privateRooms }, { issuer }) => {
    const title = event.title.trim();
    require(title !== "");
    require(rooms.hasKey(requestId()) === false);
    privateRooms.putKey(compositeKey(issuer, requestId()), {
      title: title,
      id: requestId(),
    });
  },
);

const rename = handler<RoomTitle, Pick<Home, "privateRooms">>(
  (event, { privateRooms }, { issuer }) => {
    const key = compositeKey(issuer, event.roomId);
    require(privateRooms.hasKey(key));
    const title = event.title.trim();
    require(title !== "");
    privateRooms.putKey(key, { title: title, id: event.roomId });
  },
);

const addFavorite = handler<
  Activation,
  Pick<Home, "rooms" | "privateRooms" | "favorites">
>(
  (event, { rooms, privateRooms, favorites }, { issuer }) => {
    const shared = rooms.hasKey(event.roomId);
    const key = compositeKey(issuer, event.roomId);
    require(shared || privateRooms.hasKey(key));
    favorites.putKey(key, {
      roomId: event.roomId,
      shared: shared,
    }, favorites.hasKey(key) === false);
  },
);

const removeFavorite = handler<Activation, Pick<Home, "favorites">>(
  (event, { favorites }, { issuer }) => {
    const key = compositeKey(issuer, event.roomId);
    favorites.deleteKey(key, favorites.hasKey(key));
  },
);

export default pattern<Home, Output>((
  {
    rooms,
    profiles,
    namedProfiles,
    selectedProfiles,
    activations,
    privateRooms,
    favorites,
  },
  { viewer },
) => ({
  rooms: rooms.toSorted(compareRowKeys).map((row) => ({
    $key: rowKey(row),
    title: row.title,
  })),
  activeRoom: activations.get()?.roomId ?? null,
  profile: profiles.get(),
  selectedProfile: selectedProfiles.get()?.profileId ?? null,
  namedProfiles: namedProfiles.toSorted((a, b) =>
    compareText(a.name, b.name) || compareRowKeys(a, b)
  ).map((row) => ({ $key: row.profileId, name: row.name, bio: row.bio })),
  privateRooms: privateRooms.toSorted((a, b) =>
    compareText(a.id, b.id) || compareRowKeys(a, b)
  )
    .map((row) => ({ $key: row.id, title: row.title })),
  favorites: favorites.map((row) => ({
    $key: row.roomId,
    shared: row.shared,
    title: row.shared
      ? rooms.field(row.roomId, "title")!
      : privateRooms.field(compositeKey(viewer, row.roomId), "title")!,
  })).toSorted((a, b) => compareText(a.$key, b.$key)),
  addFavorite: addFavorite({ rooms, privateRooms, favorites }),
  removeFavorite: removeFavorite({ favorites }),
  editProfile: edit({ profiles }),
  createProfile: createProfile({ namedProfiles }),
  selectProfile: selectProfile({ namedProfiles, selectedProfiles }),
  editNamedProfile: editNamedProfile({ namedProfiles }),
  activateRoom: activate({ rooms, privateRooms, activations }),
  addRoom: add({ rooms, privateRooms }),
  renameRoom: rename({ privateRooms }),
  [UI]: template((view: Visible, verbs: Verbs) => (
    <div className="stack home-directory">
      <div className="home-tabs" aria-label="Home sections">
        <a data-shell-tab="spaces">Spaces</a>
        <a data-shell-tab="favorites">Favorites</a>
        <a data-shell-tab="profile">Profile</a>
      </div>
      <section
        className="panel home-spaces"
        data-shell-panel="spaces"
        aria-label="Spaces"
      >
        <h2>My Spaces</h2>
        <p className="meta">
          Open General, a shared room you can access, or a personal room.
        </p>
        {view.rooms.map((room) => (
          <div key={room.$key} className="room">
            <h3>{room.title}</h3>
            {room.sharedRoom && <p className="meta">Shared room</p>}
            <div className="actions">
              <button
                type="button"
                disabled={view.activeRoom === room.$key}
                onClick={() => verbs.activateRoom({ roomId: room.$key })}
              >
                {view.activeRoom === room.$key ? "Selected" : "Select"}
              </button>
              <a
                className="action-link"
                href={room.sharedRoom
                  ? "#fabrichat?instance=" + room.$key
                  : "#fabrichat"}
              >
                Open room
              </a>
              <span className="actions">
                {view.favorites.some((favorite) => favorite.$key === room.$key)
                  ? (
                    <button
                      type="button"
                      data-writer-only=""
                      aria-label={"Remove " + room.title + " from favorites"}
                      onClick={() =>
                        verbs.removeFavorite({ roomId: room.$key })}
                    >
                      Unfavorite
                    </button>
                  )
                  : (
                    <button
                      type="button"
                      data-writer-only=""
                      aria-label={"Add " + room.title + " to favorites"}
                      onClick={() => verbs.addFavorite({ roomId: room.$key })}
                    >
                      Favorite
                    </button>
                  )}
              </span>
            </div>
          </div>
        ))}
        {view.privateRooms.map((room) => (
          <div key={room.$key} className="room">
            <h3>{room.title}</h3>
            <div className="actions">
              <button
                type="button"
                disabled={view.activeRoom === room.$key}
                onClick={() => verbs.activateRoom({ roomId: room.$key })}
              >
                {view.activeRoom === room.$key ? "Selected" : "Select"}
              </button>
              <a
                className="action-link"
                href={"#fabrichat?instance=" + room.$key}
              >
                Open room
              </a>
              {view.favorites.some((favorite) => favorite.$key === room.$key)
                ? (
                  <button
                    type="button"
                    data-writer-only=""
                    aria-label={"Remove " + room.title + " from favorites"}
                    onClick={() => verbs.removeFavorite({ roomId: room.$key })}
                  >
                    Unfavorite
                  </button>
                )
                : (
                  <button
                    type="button"
                    data-writer-only=""
                    aria-label={"Add " + room.title + " to favorites"}
                    onClick={() => verbs.addFavorite({ roomId: room.$key })}
                  >
                    Favorite
                  </button>
                )}
            </div>
            <form
              className="form"
              onSubmit={submit(verbs.renameRoom, { roomId: room.$key })}
            >
              <label className="field">
                New room name<input name="title" maxLength={80} required />
              </label>
              <button type="submit">Rename private room</button>
            </form>
          </div>
        ))}
        <form className="form" onSubmit={submit(verbs.addRoom)}>
          <label className="field">
            Private room name<input name="title" maxLength={80} required />
          </label>
          <button type="submit" className="primary">Create private room</button>
        </form>
      </section>
      <section
        className="panel home-favorites"
        data-shell-panel="favorites"
        aria-label="Favorites"
      >
        <h2>Favorites</h2>
        {view.favorites.length === 0 && (
          <p className="meta">No favorites yet.</p>
        )}
        {view.favorites.map((favorite) => (
          <div key={favorite.$key} className="room">
            <h3>{favorite.title}</h3>
            <div className="actions">
              <a
                className="action-link"
                href={favorite.shared && !favorite.sharedRoom
                  ? "#fabrichat"
                  : "#fabrichat?instance=" + favorite.$key}
              >
                Open room
              </a>
              <button
                type="button"
                data-writer-only=""
                aria-label={"Remove " + favorite.title + " from favorites"}
                onClick={() =>
                  verbs.removeFavorite({ roomId: favorite.$key })}
              >
                Unfavorite
              </button>
            </div>
          </div>
        ))}
      </section>
      <section
        className="panel home-profiles"
        data-shell-panel="profile"
        aria-label="Profile"
      >
        <h2>Profile</h2>
        <h3>Your profiles</h3>
        <div className="room">
          <h3>{view.profile?.name ?? "Create your profile"}</h3>
          {!view.selectedProfile
            ? (
              <form className="form" onSubmit={submit(verbs.editProfile)}>
                <label className="field">
                  Name<input
                    name="name"
                    maxLength={80}
                    required
                    value={view.profile?.name ?? ""}
                  />
                </label>
                <label className="field">
                  Bio<textarea
                    name="bio"
                    aria-label="Bio"
                    maxLength={500}
                    value={view.profile?.bio ?? ""}
                  />
                </label>
                <button type="submit" className="primary">
                  {view.profile?.name ? "Save profile" : "Create profile"}
                </button>
              </form>
            )
            : (
              <button
                type="button"
                onClick={() => verbs.selectProfile({ profileId: "" })}
              >
                Select original profile
              </button>
            )}
        </div>
        {view.namedProfiles.map((profile) => (
          <div key={profile.$key} className="room">
            <h3>{profile.name}</h3>
            {view.selectedProfile === profile.$key
              ? (
                <form
                  className="form"
                  onSubmit={submit(verbs.editNamedProfile, {
                    profileId: profile.$key,
                  })}
                >
                  <label className="field">
                    Name<input
                      name="name"
                      maxLength={80}
                      required
                      value={profile.name}
                    />
                  </label>
                  <label className="field">
                    Bio<textarea
                      name="bio"
                      aria-label="Bio"
                      maxLength={500}
                      value={profile.bio}
                    />
                  </label>
                  <button type="submit" className="primary">
                    Save profile
                  </button>
                </form>
              )
              : (
                <button
                  type="button"
                  aria-label={"Select profile " + profile.name}
                  onClick={() =>
                    verbs.selectProfile({ profileId: profile.$key })}
                >
                  Select profile
                </button>
              )}
          </div>
        ))}
        {view.profile?.name && (
          <section className="room">
            <h3>Add another profile</h3>
            <form className="form" onSubmit={submit(verbs.createProfile)}>
              <label className="field">
                New profile name<input name="name" maxLength={80} required />
              </label>
              <label className="field">
                New profile bio<textarea name="bio" maxLength={500} />
              </label>
              <button type="submit">Create profile</button>
            </form>
          </section>
        )}
      </section>
    </div>
  )),
}));
