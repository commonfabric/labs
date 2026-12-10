import {
  handler,
  pattern,
  type PerSpace,
  type PerUser,
  type Statement,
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

interface Output {
  rooms: RoomCard[];
  activeRoom: string | null;
  profile: Profile | null;
  privateRooms: RoomCard[];
  editProfile: Verb<Profile>;
  activateRoom: Verb<Activation>;
  addRoom: Verb<Room>;
}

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
}));
