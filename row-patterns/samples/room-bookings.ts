import {
  handler,
  pattern,
  type PerSpace,
  type Verb,
} from "@commonfabric/pattern-language";
import {
  compareRowKeys,
  type LocalRelation,
  requestId,
  rowKey,
} from "@commonfabric/pattern-language/prototype";

interface Room {
  code: string;
  name: string;
}

interface Reservation {
  roomCode: string;
  attendee: string;
}

interface State {
  rooms: PerSpace<LocalRelation<Room, "writer">>;
  reservations: PerSpace<LocalRelation<Reservation, "writer">>;
}

interface Output {
  rooms: { $key: string; room: string; bookings: number }[];
  addRoom: Verb<Room>;
  book: Verb<Reservation>;
}

const addRoom = handler<Room, Pick<State, "rooms">>((event, { rooms }) => {
  rooms.putKey(requestId(), { code: event.code, name: event.name });
});

const book = handler<Reservation, Pick<State, "reservations">>(
  (event, { reservations }) => {
    reservations.putKey(requestId(), {
      roomCode: event.roomCode,
      attendee: event.attendee,
    });
  },
);

export default pattern<State, Output>(({ rooms, reservations }) => ({
  rooms: rooms.toSorted(compareRowKeys).slice(0, 20).map((room) => ({
    $key: rowKey(room),
    room: room.name,
    bookings: reservations.filter((booking) => booking.roomCode === room.code)
      .length,
  })),
  addRoom: addRoom({ rooms }),
  book: book({ reservations }),
}));
