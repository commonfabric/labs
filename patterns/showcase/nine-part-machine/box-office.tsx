/**
 * Where people get their seats at the machine, under the name in their own
 * profile. This is a page of its own because it reads from the machine who has
 * a seat, and the server refuses to show the root of a space, which the front
 * page is, if its view reads from another instance.
 */

import {
  type AdmitsSender,
  handler,
  type InstanceRef,
  isUnavailable,
  pattern,
  type PatternState,
  type Principal,
  principalOf,
  type RequiresOwner,
  TITLE,
  UI,
  type Verb,
  type Wish,
} from "@commonfabric/pattern-language";

import type { ProfileView } from "./people.tsx";

/**
 * What the box office knows about the machine. A person has all the fields here
 * that the machine exports. With fewer, the server refuses `connect`.
 */
interface Theater {
  title: string;
  people: { principal: Principal; name: string; seated: boolean }[];
  sit: Verb<{ name: string }>;
}

type State = {
  machine?: InstanceRef<Theater>;

  /** The profile of whoever is looking, found through their home. */
  profile?: Wish<InstanceRef<ProfileView>, "home", "profile">;
};

const connect = handler<
  RequiresOwner<{ machine: InstanceRef<Theater> }>,
  State
>(({ machine }, s) => {
  s.machine = machine;
});

/** Takes a seat. The profile has to say that it belongs to the sender. */
const sit = handler<AdmitsSender<void>, State>((_, s, { issuer }) => {
  const card = s.profile?.profile;
  if (
    card === undefined ||
    principalOf(card.principal, "represents-principal") !== issuer
  ) {
    throw new Error("A seat needs the name from your profile.");
  }
  if (s.machine === undefined) throw new Error("There is no machine yet.");
  s.machine.sit({ name: card.displayName });
});

export default pattern((s: PatternState<State>, { viewer }) => {
  const card = s.profile === undefined || isUnavailable(s.profile.profile)
    ? undefined
    : s.profile.profile;
  const name = card !== undefined &&
      principalOf(card.principal, "represents-principal") === viewer
    ? card.displayName
    : "";
  const people = s.machine === undefined ? [] : s.machine.people;
  const seat = people.find((p) => p.seated && p.principal === viewer);
  return {
    title: "The box office",

    /** The viewer's name in their own profile, or "". */
    name,
    connect: connect(s),
    sit: sit(s),
    [TITLE]: "The box office",
    [UI]: (
      <section style="max-width:560px;padding:24px 0px;color:#20304a;font-family:Futura,Avenir Next,Century Gothic,sans-serif;font-size:18px;line-height:1.45">
        <h1 style="margin:0px 0px 12px;font-family:Impact,Haettenschweiler,Arial Narrow,sans-serif;font-weight:400;font-size:44px;line-height:1;text-transform:uppercase">
          The box office
        </h1>
        {seat !== undefined && (name === "" || name === seat.name)
          ? (
            <p style="margin:0px 0px 24px">
              You have a seat,{" "}
              {seat.name}. When you turn the crank, the others see your name.
            </p>
          )
          : (
            <div>
              <p style="margin:0px 0px 16px">
                With a seat, the others see your name when you turn the crank.
                It comes from your profile, which you can make on your home
                page. You can also turn the crank without a seat.
              </p>
              <button
                type="button"
                style="min-height:44px;margin:0px 0px 8px;padding:14px 22px;border:0px;border-radius:6px;background-color:#ffc629;color:#20304a;font-size:18px;font-weight:700;cursor:pointer"
                data-pending-group="seat"
                data-pending-text="Tearing off your ticket…"
                onClick={sit(s)}
              >
                {name === "" ? "Take a seat" : `Take a seat as ${name}`}
              </button>
              <p style="min-height:26px;margin:0px 0px 12px">
                <span data-pending-output="seat" />
              </p>
            </div>
          )}
        {s.machine === undefined
          ? null
          : (
            <a href={s.machine} style="color:#20304a;font-weight:700">
              Go to the machine
            </a>
          )}
      </section>
    ),
  };
});
