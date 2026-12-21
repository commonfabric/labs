/** Delivers room callbacks after a simulated proposal review. */
import {
  type Default,
  handler,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";
import { created, outcomes, type Proposal, type Starts } from "./starts.ts";
interface Manager extends Starts {
  proposals: Default<Proposal[], []>;
  prepared: Default<boolean, false>;
}
// The shell provides distinct prepared sessions. The native Delivery tests
// exercise allocation through beginStart before delivering these callbacks.
const select = handler<{ session: number }, Manager>(({ session }, s) => {
  s.startSession = session;
});
const name = handler<{ detail: { value: string } }, Manager>(
  ({ detail }, s) => {
    s.name = detail.value;
  },
);
const prepare = handler<void, Manager>((_, s) => {
  const proposal = s.proposals.at(0);
  if (proposal === undefined) throw new Error("No proposal.");
  proposal.session = s.startSession;
  proposal.title = s.name;
  s.prepared = true;
});

/** The shell reports a new address and the grants it issued. */
export const ManagerView = pattern((s: PatternState<Manager>, { viewer }) => {
  const open = select(s);
  const complete = created(s);
  const results = outcomes(s.requests, s.startSession);
  const root = "cf://localhost/" + s.name + "/~root";

  return {
    [UI]: (
      <div>
        <button type="button" onClick={() => open({ session: 1 })}>
          First tab
        </button>
        <button type="button" onClick={() => open({ session: 2 })}>
          Second tab
        </button>
        <cf-input oncf-submit={name(s)} />
        <button type="button" onClick={prepare(s)}>Prepare</button>
        <button type="button" onClick={() => complete({ root, subjects: [] })}>
          Complete
        </button>
        <button
          type="button"
          onClick={() =>
            complete({ root, subjects: [{ role: "writer", subject: viewer }] })}
        >
          Unexpected grant
        </button>
        <h2>{s.startSession}</h2>
        <small>{results.at(0)?.root ?? "None"}</small>
        <small>{results.at(1)?.root ?? "None"}</small>
        {s.requests.map((r) => <span>{r.session}</span>)}
        {s.rooms.map((room) => (
          <p>{room.peer === undefined ? "Group" : "Direct"} {room.title}</p>
        ))}
        {s.requests.map((request) => <code>{request.root}</code>)}
      </div>
    ),
  };
});
