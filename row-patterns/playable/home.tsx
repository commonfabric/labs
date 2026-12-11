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

interface Activation {
  roomId: string;
}

type RoomTitle = Activation & Room;

interface PersonalRoom extends Statement {
  title: string;
  id: string;
}

interface Home {
  rooms: PerSpace<LocalRelation<Room, "owner">>;
  profiles: PerUser<Writable<Profile | null>>;
  activations: PerUser<Writable<Activation | null>>;
  privateRooms: PerUser<LocalRelation<PersonalRoom, "issuer", "issuer">>;
}

interface RoomCard {
  $key: string;
  title: string;
}

interface Visible {
  rooms: RoomCard[];
  activeRoom: string | null;
  profile: Profile | null;
  privateRooms: RoomCard[];
}

interface Verbs {
  editProfile: Verb<Profile>;
  activateRoom: Verb<Activation>;
  addRoom: Verb<Room>;
  renameRoom: Verb<RoomTitle>;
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

export default pattern<Home, Output>((
  { rooms, profiles, activations, privateRooms },
) => ({
  rooms: rooms.toSorted(compareRowKeys).map((row) => ({
    $key: rowKey(row),
    title: row.title,
  })),
  activeRoom: activations.get()?.roomId ?? null,
  profile: profiles.get(),
  privateRooms: privateRooms.toSorted((a, b) =>
    compareText(a.id, b.id) || compareRowKeys(a, b)
  )
    .map((row) => ({ $key: row.id, title: row.title })),
  editProfile: edit({ profiles }),
  activateRoom: activate({ rooms, privateRooms, activations }),
  addRoom: add({ rooms, privateRooms }),
  renameRoom: rename({ privateRooms }),
  [UI]: template((view: Visible, verbs: Verbs) => (
    <div className="columns home-columns">
      <section className="panel">
        <h2>Rooms</h2>
        <p className="meta">
          Open the shared General room or create a personal room only you can
          open.
        </p>
        {view.rooms.map((room) => (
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
              <a className="action-link" href="#fabrichat">Open room</a>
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
      <section className="panel">
        <h2>Your profile</h2>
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
              maxLength={500}
              value={view.profile?.bio ?? ""}
            />
          </label>
          <button type="submit" className="primary">Save profile</button>
        </form>
        <p className="meta" data-reader-only="">
          {view.profile?.name ?? "No profile has been set."}
        </p>
      </section>
    </div>
  )),
}));
