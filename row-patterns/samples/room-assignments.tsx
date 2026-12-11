import {
  handler,
  pattern,
  type PerSpace,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";
import {
  joinRows,
  type LocalRelation,
  requestId,
  submit,
  template,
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

interface Visible {
  assignments: { $key: string; room: string; attendee: string }[];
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
      attendee: event.attendee,
    });
  },
);

export default pattern<State, Visible & Verbs & { [UI]: unknown }>((
  { rooms, reservations },
) => ({
  assignments: joinRows(
    rooms,
    "code",
    reservations,
    "roomCode",
    50,
    (room, reservation) => ({
      room: room.name,
      attendee: reservation.attendee,
    }),
  ),
  addRoom: addRoom({ rooms }),
  reserve: reserve({ reservations }),
  [UI]: template((view: Visible, verbs: Verbs) => (
    <section>
      <h2>Room assignments</h2>
      <form onSubmit={submit(verbs.addRoom)}>
        <label>
          Room code<input name="code" required />
        </label>
        <label>
          Room name<input name="name" required />
        </label>
        <button type="submit">Add room</button>
      </form>
      <form onSubmit={submit(verbs.reserve)}>
        <label>
          Reservation room code<input name="roomCode" required />
        </label>
        <label>
          Attendee<input name="attendee" required />
        </label>
        <button type="submit">Reserve</button>
      </form>
      <ol>
        {view.assignments.map((pair) => (
          <li key={pair.$key}>{pair.room} · {pair.attendee}</li>
        ))}
      </ol>
    </section>
  )),
}));
