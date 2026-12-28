/**
 * The front page of the space the machine stands in. It is a pattern of its
 * own so that the machine can be installed, replaced or joined by a second one
 * without the address of the space changing.
 */

import {
  handler,
  type InstanceRef,
  members,
  myRole,
  pattern,
  type PatternState,
  type RequiresOwner,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

interface Titled {
  title: string;
}

/**
 * The bench and the box office know the machine, so the machine must not know
 * them: a handler on either side would follow that loop until it is refused.
 * The door is where a person gets from one to the other.
 */
type State = {
  machine?: InstanceRef<Titled>;
  bench?: InstanceRef<Titled>;
  office?: InstanceRef<Titled>;
};

const put = handler<
  RequiresOwner<{
    machine: InstanceRef<Titled>;
    bench: InstanceRef<Titled>;
    office: InstanceRef<Titled>;
  }>,
  State
>(({ machine, bench, office }, s) => {
  s.machine = machine;
  s.bench = bench;
  s.office = office;
});

/** The shell has already changed the members by the time this runs. */
const letIn = handler<RequiresOwner<{ subject: string; role: string }>, State>(
  () => {},
);

export default pattern((s: PatternState<State>) => ({
  put: put(s),
  letIn: letIn(s),
  [TITLE]: "The room with the machine in it",
  [UI]: (
    <section style="padding:24px 0px;color:#20304a;font-family:Futura,Avenir Next,Century Gothic,sans-serif">
      <h1 style="margin:0px 0px 12px;font-family:Impact,Haettenschweiler,Arial Narrow,sans-serif;font-weight:400;font-size:56px;line-height:0.95;text-transform:uppercase;color:#d5352b">
        Nine-Part Machine
      </h1>
      <p style="margin:0px 0px 20px;font-size:18px;line-height:1.45;max-width:560px">
        Nine people each built one part of a machine for a marble. None of them
        has seen what the others made.
      </p>
      {s.machine === undefined
        ? <p>The machine has not been delivered yet.</p>
        : (
          <a
            href={s.machine}
            style="display:inline-block;padding:14px 22px;border-radius:6px;background-color:#ffc629;color:#20304a;font-size:18px;font-weight:700;text-decoration:none"
          >
            Go to the machine
          </a>
        )}
      {s.office === undefined
        ? null
        : (
          <p style="margin:28px 0px 0px;font-size:18px;line-height:1.45;max-width:560px">
            <a href={s.office} style="color:#20304a;font-weight:700">
              Take a seat at the box office
            </a>{" "}
            first, and the others see your name when you turn the crank.
          </p>
        )}
      {s.bench === undefined
        ? null
        : (
          <p style="margin:12px 0px 0px;font-size:18px;line-height:1.45;max-width:560px">
            You can also{" "}
            <a href={s.bench} style="color:#20304a;font-weight:700">
              build a panel at the bench
            </a>{" "}
            and hang it in the machine for the next marble.
          </p>
        )}
      {members().some((m) =>
          m.subject === undefined && m.group === undefined &&
          m.role === "writer"
        )
        ? (
          <p style="margin:36px 0px 0px;font-size:15px;line-height:1.45;max-width:560px">
            Everybody with an account here can come in and turn the crank.
          </p>
        )
        : myRole() === "owner"
        ? (
          <p style="margin:36px 0px 0px;font-size:15px;line-height:1.45;max-width:560px">
            Nobody else can come in yet. To let in everybody with an account
            here:{" "}
            <cf-space-act
              act="grant"
              subject="everyone"
              role="writer"
              verb="letIn"
            />
          </p>
        )
        : null}
    </section>
  ),
}));
