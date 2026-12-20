// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** An open room catalog with a provider-owned view and a shared verb. */

// deno-lint-ignore cf-package/no-self-import -- Exercise the public authoring surface.
import {
  handler,
  type InstanceRef,
  type Members,
  pattern,
  type PatternState,
  type PerUser,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";

interface RoomView {
  label: string;
  join: Verb<void>;
}
interface Manager {
  rooms: Members<RoomView>;
  current?: PerUser<InstanceRef<RoomView>>;
}
const pick = handler<{ room: InstanceRef<RoomView> }, Manager>(
  ({ room }, s) => {
    if (!s.rooms.includes(room)) throw new Error("Unknown placement.");
    s.current = room;
  },
);
const join = handler<void, Manager>((_, s) => {
  const room = s.current;
  if (room === undefined || !s.rooms.includes(room)) {
    throw new Error("Unknown placement.");
  }
  room.join();
});

/** The selected placement owns its composer and messages. */
export const Catalog = pattern((s: PatternState<Manager>) => {
  const open = pick(s);
  return {
    open,
    join: join(s),
    [UI]: (
      <section>
        <nav>
          {s.rooms.map((room) => (
            <button
              type="button"
              onClick={() => open({ room })}
            >
              {room.label}
            </button>
          ))}
        </nav>
        {s.current !== undefined && (
          <article>
            <button type="button" onClick={join(s)}>Join</button>
            {s.current}
          </article>
        )}
      </section>
    ),
  };
});
