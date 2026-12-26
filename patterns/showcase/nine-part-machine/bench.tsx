/**
 * The bench, where somebody builds a panel out of parts before the others see
 * it. A finished one is handed to the machine, which gets a panel like any
 * other and never learns that it came from here.
 */

import {
  type Default,
  handler,
  type InstanceRef,
  isUnavailable,
  pattern,
  type PatternState,
  type PerSession,
  type Principal,
  principalOf,
  type RequiresOwner,
  TITLE,
  UI,
  type Verb,
  type Wish,
} from "@commonfabric/pattern-language";

import type { AnyPanel } from "./panel.ts";
import { Initial, pictureOf, Portrait, type ProfileView } from "./people.tsx";
import { Pegboard } from "./panels/pegboard.tsx";
import { Street } from "./panels/street.tsx";

/** As much of the machine as the bench needs. */
interface Wall {
  title: string;
  add: Verb<{ panel: AnyPanel }>;
}

interface Work {
  readonly panel: AnyPanel;
  readonly by: Principal;

  /** The profile the name on the cover came from. */
  readonly profile?: InstanceRef<ProfileView>;
}

type State = {
  machine?: InstanceRef<Wall>;
  works: Default<Work[], []>;

  /** The profile of whoever is looking, found through their home. */
  profile?: Wish<InstanceRef<ProfileView>, "home", "profile">;

  /** What somebody without a profile wants on the cover of the next panel. */
  name: PerSession<Default<string, "">>;
};

/** The name in the profile, if the profile says that it belongs to `who`. */
function signature(s: PatternState<State>, who: Principal): string | undefined {
  const card = s.profile?.profile;
  if (card === undefined) return undefined;
  return principalOf(card.principal, "represents-principal") === who
    ? card.displayName
    : undefined;
}

const connect = handler<RequiresOwner<{ machine: InstanceRef<Wall> }>, State>(
  ({ machine }, s) => {
    s.machine = machine;
  },
);

const pegboard = handler<{ builder: string }, State>(
  ({ builder }, s, { issuer }) => {
    const name = signature(s, issuer);
    const panel: AnyPanel = Pegboard({ builder: name ?? builder });
    const profile = name === undefined ? undefined : s.profile;
    s.works.push({ panel, by: issuer, profile });
    s.name = "";
  },
);

const street = handler<{ builder: string }, State>(
  ({ builder }, s, { issuer }) => {
    const name = signature(s, issuer);
    const panel: AnyPanel = Street({ builder: name ?? builder });
    const profile = name === undefined ? undefined : s.profile;
    s.works.push({ panel, by: issuer, profile });
    s.name = "";
  },
);

const sign = handler<{ value: string }, State>(({ value }, s) => {
  s.name = value;
});

/** Hands the panel over. A send must be the only thing a handler does. */
const hang = handler<{ work: Work }, State>(({ work }, s, ctx) => {
  if (work.by !== ctx.issuer) throw new Error("That one is not yours.");
  if (s.machine === undefined) throw new Error("There is no machine.");
  s.machine.add({ panel: work.panel });
});

/** Clears a panel off the bench. It stays in the machine if it hangs there. */
const clear = handler<{ work: Work }, State>(({ work }, s, ctx) => {
  if (work.by !== ctx.issuer) throw new Error("That one is not yours.");
  s.works.remove(work);
});

const button =
  "min-height:44px;padding:10px 16px;border:0px;border-radius:6px;background-color:#ffc629;color:#20304a;font-size:16px;font-weight:700;cursor:pointer";

function start(ready: boolean): string {
  return `${button};opacity:${ready ? 1 : 0.45}`;
}

const quiet =
  "min-height:44px;padding:8px 14px;border:2px solid #20304a;border-radius:6px;background-color:transparent;color:#20304a;font-size:16px;font-weight:700;cursor:pointer";

/** Makes new panels of the two kinds that are built by placing parts. */
export const Bench = pattern((s: PatternState<State>, { viewer }) => {
  const makePegboard = pegboard(s);
  const makeStreet = street(s);
  const handOver = hang(s);
  const wipe = clear(s);
  const card = s.profile === undefined || isUnavailable(s.profile.profile)
    ? undefined
    : s.profile.profile;
  const name = card !== undefined &&
      principalOf(card.principal, "represents-principal") === viewer
    ? card.displayName
    : s.name;
  const signed = card !== undefined &&
    principalOf(card.principal, "represents-principal") === viewer;
  return {
    title: "The bench",
    works: s.works,
    connect: connect(s),
    pegboard: makePegboard,
    street: makeStreet,
    hang: handOver,
    clear: wipe,
    [TITLE]: "The bench",
    [UI]: (
      <section style="max-width:720px;margin:0px auto;padding:24px 16px 60px;box-sizing:border-box;color:#20304a;font-family:Futura,Avenir Next,Century Gothic,sans-serif;font-size:17px;line-height:1.45">
        <h1 style="margin:0px 0px 8px;font-family:Impact,Haettenschweiler,Arial Narrow,sans-serif;font-weight:400;font-size:44px;line-height:1;text-transform:uppercase">
          The bench
        </h1>
        <p style="margin:0px 0px 20px">
          Build a panel here, where the others only see its cover. Hang it in
          the machine when it is ready, or when it is Friday.
        </p>
        {signed
          ? (
            <p style="margin:0px 0px 12px">
              The cover will say <b>{name}</b>, as your profile does.
            </p>
          )
          : (
            <label style="display:block;max-width:320px;font-size:15px;font-weight:700">
              Your name
              <input
                aria-label="Your name"
                value={s.name}
                onChange={sign(s)}
                style="display:block;box-sizing:border-box;width:100%;min-height:44px;margin:4px 0px 10px;padding:8px 10px;border:2px solid #20304a;border-radius:6px;font-size:16px"
              />
            </label>
          )}
        <div style="display:flex;flex-wrap:wrap;gap:8px;margin:0px 0px 28px">
          <button
            type="button"
            disabled={name === ""}
            style={start(name !== "")}
            data-pending-group="start"
            data-pending-text="Fetching a board…"
            onClick={() => makePegboard({ builder: name })}
          >
            Start a pegboard
          </button>
          <button
            type="button"
            disabled={name === ""}
            style={start(name !== "")}
            data-pending-group="start"
            data-pending-text="Fetching a street…"
            onClick={() => makeStreet({ builder: name })}
          >
            Start a street
          </button>
          <span data-pending-output="start" style="align-self:center" />
        </div>
        {s.works.map((work) => {
          const n = s.works.findIndex((x) => x === work);
          const picture = work.profile === undefined
            ? undefined
            : pictureOf(work.profile);
          return (
            <div style="width:320px;margin:0px 0px 28px">
              <div style="position:relative;width:320px;height:220px;overflow:hidden;background-color:#20304a;color:#f7efe0">
                {work.by === viewer
                  ? <div>{work.panel}</div>
                  : (
                    <div style="display:flex;align-items:center;gap:12px;padding:20px;font-size:20px;line-height:1.3">
                      {picture === undefined
                        ? <Initial name={work.panel.builder} size={56} />
                        : (
                          <Portrait
                            name={work.panel.builder}
                            size={56}
                            picture={picture}
                          />
                        )}
                      <span>{work.panel.builder} is building this one.</span>
                    </div>
                  )}
              </div>
              {work.by === viewer
                ? (
                  <div style="display:flex;flex-wrap:wrap;gap:8px;margin:10px 0px 0px">
                    <button
                      type="button"
                      disabled={s.machine === undefined}
                      style={button}
                      data-pending-group={`work ${n}`}
                      data-pending-text="Carrying it over…"
                      onClick={() => handOver({ work })}
                    >
                      Hang it in the machine
                    </button>
                    <button
                      type="button"
                      style={quiet}
                      data-pending-group={`work ${n}`}
                      data-pending-text="Sweeping up…"
                      onClick={() => wipe({ work })}
                    >
                      Clear it away
                    </button>
                    <span
                      data-pending-output={`work ${n}`}
                      style="align-self:center"
                    />
                  </div>
                )
                : null}
            </div>
          );
        })}
        {s.machine === undefined
          ? null
          : <a href={s.machine} style="color:#20304a">Back to the machine</a>}
      </section>
    ),
  };
});

export default Bench;
