/** Ring Loops stores shared edits separately from viewer settings. */

import {
  type BlobRef,
  type Default,
  guest,
  handler,
  type InstanceRef,
  isUnavailable,
  pattern,
  type PatternState,
  type PerSpace,
  type PerUser,
  type Presence,
  type Principal,
  principalOf,
  TITLE,
  UI,
  type Wish,
} from "@commonfabric/pattern-language";

/** What a public profile space exports (`patterns/system/profile`). */
interface ProfileView {
  profile?: { principal: Principal; displayName: string; picture?: BlobRef };
}

import type { Contract, Jam, Note } from "./contract.ts";

/** Shared rows and scoped preferences projected into the frame. */
interface State {
  notes: PerSpace<Default<Note[], []>>;
  tempoBpm: PerSpace<Default<number, 96>>;
  volume: PerUser<Default<number, 0.7>>;
  color: PerUser<Default<string, "">>;
  muted: PerUser<Default<{ ringId: string }[], []>>;
  started: PerSpace<Default<boolean, false>>;
  jam: Presence<Jam>;
  profile?: Wish<InstanceRef<ProfileView>, "home", "profile">;
}

const Frame = guest<Contract>({
  document: "./guest.html",
  script: "./guest.js",
  grants: ["autoplay"],
});

const start = handler<void, State>((_, s) => {
  if (s.started) return;
  for (
    const row of [{
      ring: "drums",
      step: 0,
      lane: 0,
      color: "#8b93a7",
      agentName: "Starter",
    }, {
      ring: "drums",
      step: 8,
      lane: 0,
      color: "#8b93a7",
      agentName: "Starter",
    }, {
      ring: "drums",
      step: 4,
      lane: 1,
      color: "#8b93a7",
      agentName: "Starter",
    }, {
      ring: "drums",
      step: 12,
      lane: 1,
      color: "#8b93a7",
      agentName: "Starter",
    }, {
      ring: "drums",
      step: 6,
      lane: 2,
      color: "#8b93a7",
      agentName: "Starter",
    }, {
      ring: "drums",
      step: 14,
      lane: 2,
      color: "#8b93a7",
      agentName: "Starter",
    }, {
      ring: "bells",
      step: 0,
      lane: 4,
      color: "#8b93a7",
      agentName: "Starter",
    }, {
      ring: "bells",
      step: 7,
      lane: 2,
      color: "#8b93a7",
      agentName: "Starter",
    }, {
      ring: "bass",
      step: 0,
      lane: 0,
      color: "#8b93a7",
      agentName: "Starter",
    }, {
      ring: "bass",
      step: 12,
      lane: 2,
      color: "#8b93a7",
      agentName: "Starter",
    }, {
      ring: "pluck",
      step: 0,
      lane: 0,
      color: "#8b93a7",
      agentName: "Starter",
    }, {
      ring: "pluck",
      step: 10,
      lane: 4,
      color: "#8b93a7",
      agentName: "Starter",
    }, {
      ring: "pluck",
      step: 20,
      lane: 2,
      color: "#8b93a7",
      agentName: "Starter",
    }]
  ) s.notes.push(row);
  s.started = true;
});

/** Rejects any placement outside the instrument's step and lane grid. */
function checkPosition(ring: string, step: number, lane: number): void {
  const limit = ring === "drums"
    ? 16
    : ring === "bells"
    ? 20
    : ring === "bass"
    ? 24
    : ring === "pluck"
    ? 32
    : 0;
  if (
    step < 0 || step >= limit || step % 1 !== 0 || lane < 0 ||
    lane >= 5 || lane % 1 !== 0
  ) throw new Error("Choose a valid note.");
}

const addNotes = handler<
  {
    notes: { ring: string; step: number; lane: number }[];
    agentName: string;
    color: string;
  },
  State
>((event, s, { issuer }) => {
  for (const e of event.notes) {
    checkPosition(e.ring, e.step, e.lane);
    const old = s.notes.find((n) =>
      n.ring === e.ring && n.step === e.step && n.lane === e.lane
    );
    if (old !== undefined) s.notes.remove(old);
    s.notes.push({
      ring: e.ring,
      step: e.step,
      lane: e.lane,
      agentName: event.agentName.slice(0, 80),
      color: event.color,
      author: issuer,
    });
  }
});

const addNote = handler<
  { ring: string; step: number; lane: number; by: string; color: string },
  State
>((e, s, { issuer }) => {
  checkPosition(e.ring, e.step, e.lane);
  const old = s.notes.find((n) =>
    n.ring === e.ring && n.step === e.step && n.lane === e.lane
  );
  if (old !== undefined) s.notes.remove(old);
  s.notes.push({
    ring: e.ring,
    step: e.step,
    lane: e.lane,
    agentName: e.by.slice(0, 80),
    color: e.color,
    author: issuer,
  });
});

const removeNote = handler<{ ring: string; step: number; lane: number }, State>(
  (e, s) => {
    const old = s.notes.find((n) =>
      n.ring === e.ring && n.step === e.step && n.lane === e.lane
    );
    if (old !== undefined) s.notes.remove(old);
  },
);

const clearNotes = handler<{ ring: string }, State>((e, s) => {
  for (const n of s.notes) {
    if (e.ring === "" || n.ring === e.ring) s.notes.remove(n);
  }
});

const setTempo = handler<{ bpm: number }, State>((e, s) => {
  if (e.bpm < 40 || e.bpm > 200) throw new Error("Choose 40 to 200 BPM.");
  s.tempoBpm = e.bpm;
});

const setVolume = handler<{ volume: number }, State>((e, s) => {
  if (e.volume < 0 || e.volume > 1) {
    throw new Error("Choose a volume from zero to one.");
  }
  s.volume = e.volume;
});

const setColor = handler<{ color: string }, State>((e, s) => {
  s.color = e.color;
});

const mute = handler<{ ring: string; muted: boolean }, State>((e, s) => {
  const old = s.muted.find((m) => m.ringId === e.ring);
  if (old === undefined && e.muted) s.muted.push({ ringId: e.ring });
  else if (old !== undefined && !e.muted) s.muted.remove(old);
});

/** Binds the same actions for browser and native clients. */
export default pattern((s: PatternState<State>, { viewer }) => ({
  notes: s.notes,
  tempoBpm: s.tempoBpm,
  volume: s.volume,
  color: s.color,
  muted: s.muted,
  started: s.started,
  start: start(s),
  addNote: addNote(s),
  addNotes: addNotes(s),
  removeNote: removeNote(s),
  clearNotes: clearNotes(s),
  setTempo: setTempo(s),
  setVolume: setVolume(s),
  setColor: setColor(s),
  mute: mute(s),
  [TITLE]: "Ring Loops",
  [UI]: (
    <Frame
      notes={s.notes}
      tempoBpm={s.tempoBpm}
      volume={s.volume}
      color={s.color}
      muted={s.muted}
      started={s.started}
      jam={s.jam}
      self={{
        principal: viewer,
        displayName:
          s.profile !== undefined && !isUnavailable(s.profile.profile) &&
            s.profile.profile !== undefined &&
            s.profile.profile.principal === viewer &&
            principalOf(
                s.profile.profile.principal,
                "represents-principal",
              ) === viewer
            ? s.profile.profile.displayName
            : "",
      }}
      onStart={start(s)}
      onAddNote={addNote(s)}
      onRemoveNote={removeNote(s)}
      onClearNotes={clearNotes(s)}
      onSetTempo={setTempo(s)}
      onSetVolume={setVolume(s)}
      onSetColor={setColor(s)}
      onMute={mute(s)}
    />
  ),
}));
