import {
  handler,
  pattern,
  type PerSpace,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";
import {
  compareRowKeys,
  type Integer,
  type LocalRelation,
  requestId,
  rowKey,
  submit,
  template,
} from "@commonfabric/pattern-language/prototype";

interface Room {
  code: string;
  name: string;
}

interface Reservation {
  roomCode: string;
  seats: Integer;
}

interface State {
  rooms: PerSpace<LocalRelation<Room, "writer">>;
  reservations: PerSpace<LocalRelation<Reservation, "writer">>;
}

interface Visible {
  utilization: {
    $key: string;
    room: string;
    bookings: Integer;
    occupied: Integer;
    smallest: Integer | null;
    largest: Integer | null;
  }[];
}

interface Verbs {
  addRoom: Verb<Room>;
  reserve: Verb<Reservation>;
}

const addRoom = handler<Room, Pick<State, "rooms">>((event, { rooms }) => {
  rooms.putKey(requestId(), { code: event.code, name: event.name });
});

const reserve = handler<Reservation, Pick<State, "reservations">>(
  (event, { reservations }) => {
    reservations.putKey(requestId(), {
      roomCode: event.roomCode,
      seats: event.seats,
    });
  },
);

export default pattern<State, Visible & Verbs & { [UI]: unknown }>((
  { rooms, reservations },
) => ({
  utilization: rooms.toSorted(compareRowKeys).slice(0, 20).map((room) => {
    const matches = reservations.filter((reservation) =>
      reservation.roomCode === room.code
    );
    return {
      $key: rowKey(room),
      room: room.name,
      bookings: matches.length,
      occupied: matches.reduce((total, row) => total + row.seats, 0),
      smallest: matches.reduce<Integer | null>(
        (smallest, row) =>
          smallest === null ? row.seats : Math.min(smallest, row.seats),
        null,
      ),
      largest: matches.reduce<Integer | null>(
        (largest, row) =>
          largest === null ? row.seats : Math.max(largest, row.seats),
        null,
      ),
    };
  }),
  addRoom: addRoom({ rooms }),
  reserve: reserve({ reservations }),
  [UI]: template((view: Visible, verbs: Verbs) => (
    <section>
      <h2>Room utilization</h2>
      <form onSubmit={submit(verbs.addRoom)}>
        <label>
          Room code<input name="code" required />
        </label>
        <label>
          Room name<input name="name" required />
        </label>
        <button type="submit">Add room</button>
      </form>
      <form onSubmit={submit(verbs.reserve, { seats: 4 })}>
        <label>
          Reservation room code<input name="roomCode" required />
        </label>
        <button type="submit">Reserve four seats</button>
      </form>
      <ol>
        {view.utilization.map((room) => (
          <li key={room.$key}>
            {room.room} · {room.bookings} bookings · {room.occupied}{" "}
            occupied seats
          </li>
        ))}
      </ol>
    </section>
  )),
}));
