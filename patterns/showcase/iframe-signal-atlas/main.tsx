/** Signal Propagation Atlas stores shared edits separately from viewer settings. */

import {
  type Confidential,
  type CurrentPrincipal,
  type Default,
  guest,
  handler,
  pattern,
  type PatternState,
  type PerSession,
  type PerSpace,
  type PerUser,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";
import type {
  Bookmark,
  Contract,
  FieldbookContract,
  Hypothesis,
  Observation,
  Route,
} from "./contract.ts";

/** Limits each notebook collection to the principal who owns it. */
type Private<T> = Confidential<
  T,
  readonly [{
    type: "https://commonfabric.org/cfc/atom/User";
    subject: CurrentPrincipal;
  }]
>;

/** Shared rows and scoped preferences projected into the frame. */
interface State {
  observations: PerSpace<Default<Observation[], []>>;
  routes: PerSpace<Default<Route[], []>>;
  bookmarks: PerUser<Private<Default<Bookmark[], []>>>;
  hypotheses: PerUser<Private<Default<Hypothesis[], []>>>;
  cursor: PerSession<Default<number, 72>>;
  band: PerSession<Default<string, "all">>;
  selected: PerSession<Default<string, "">>;
  terrain: PerSession<Default<boolean, true>>;
  propagation: PerSession<Default<boolean, true>>;
  showRoutes: PerSession<Default<boolean, true>>;
  x: PerSession<Default<number, 0>>;
  y: PerSession<Default<number, 0>>;
  scale: PerSession<Default<number, 1>>;
  started: PerSpace<Default<boolean, false>>;
}

const Frame = guest<Contract>({
  document: "./guest.html",
  script: "./guest.js",
});

const Fieldbook = guest<FieldbookContract>({
  document: "./fieldbook.html",
  script: "./guest.js",
});

const start = handler<void, State>((_, s) => {
  if (s.started) return;
  for (
    const row of [{
      id: "obs-aurora-12",
      label: "Aurora Shelf",
      x: 24,
      y: 31,
      observedAt: 12,
      strength: 0.78,
      band: "pulse",
    }, {
      id: "obs-cinder-27",
      label: "Cinder Cay",
      x: 42,
      y: 58,
      observedAt: 27,
      strength: 0.62,
      band: "drift",
    }, {
      id: "obs-verdant-41",
      label: "Verdant Shoal",
      x: 64,
      y: 34,
      observedAt: 41,
      strength: 0.91,
      band: "pulse",
    }, {
      id: "obs-orison-55",
      label: "Orison Atoll",
      x: 77,
      y: 67,
      observedAt: 55,
      strength: 0.7,
      band: "echo",
    }, {
      id: "obs-lantern-68",
      label: "Lantern Bank",
      x: 50,
      y: 71,
      observedAt: 68,
      strength: 0.84,
      band: "drift",
    }, {
      id: "obs-meridian-82",
      label: "Meridian Spire",
      x: 86,
      y: 23,
      observedAt: 82,
      strength: 0.73,
      band: "echo",
    }]
  ) s.observations.push(row);
  for (
    const row of [{
      id: "route-aurora-cinder",
      fromObservationId: "obs-aurora-12",
      toObservationId: "obs-cinder-27",
      departedAt: 15,
      duration: 18,
      band: "pulse",
    }, {
      id: "route-cinder-verdant",
      fromObservationId: "obs-cinder-27",
      toObservationId: "obs-verdant-41",
      departedAt: 31,
      duration: 16,
      band: "drift",
    }, {
      id: "route-verdant-orison",
      fromObservationId: "obs-verdant-41",
      toObservationId: "obs-orison-55",
      departedAt: 45,
      duration: 17,
      band: "pulse",
    }, {
      id: "route-orison-lantern",
      fromObservationId: "obs-orison-55",
      toObservationId: "obs-lantern-68",
      departedAt: 58,
      duration: 15,
      band: "echo",
    }, {
      id: "route-lantern-meridian",
      fromObservationId: "obs-lantern-68",
      toObservationId: "obs-meridian-82",
      departedAt: 72,
      duration: 16,
      band: "drift",
    }]
  ) s.routes.push(row);
  s.started = true;
});

/** Checks the bands understood by the field and route renderers. */
function checkBand(band: string): void {
  if (band !== "pulse" && band !== "echo" && band !== "drift") {
    throw new Error("Unknown band.");
  }
}

const observe = handler<
  {
    newId: string;
    label: string;
    x: number;
    y: number;
    observedAt: number;
    strength: number;
    band: string;
  },
  State
>((e, s) => {
  checkBand(e.band);
  if (
    e.x < 0 || e.x > 120 || e.y < 0 || e.y > 75 ||
    e.observedAt < 0 || e.observedAt > 100 || e.strength < 0.1 || e.strength > 1
  ) throw new Error("Invalid measurement.");
  if (s.observations.some((o) => o.id === e.newId) || e.label.trim() === "") {
    throw new Error("Invalid observation.");
  }
  s.observations.push({
    id: e.newId,
    label: e.label,
    x: e.x,
    y: e.y,
    observedAt: e.observedAt,
    strength: e.strength,
    band: e.band,
  });
});

const link = handler<
  {
    newId: string;
    fromObservationId: string;
    toObservationId: string;
    departedAt: number;
    duration: number;
    band: string;
  },
  State
>((e, s) => {
  checkBand(e.band);
  if (e.duration <= 0 || s.routes.some((r) => r.id === e.newId)) {
    throw new Error("Invalid route.");
  }
  if (
    e.fromObservationId === e.toObservationId || !s.observations.some((o) =>
      o.id === e.fromObservationId
    ) || !s.observations.some((o) => o.id === e.toObservationId)
  ) throw new Error("Choose distinct observations.");
  s.routes.push({
    id: e.newId,
    fromObservationId: e.fromObservationId,
    toObservationId: e.toObservationId,
    departedAt: e.departedAt,
    duration: e.duration,
    band: e.band,
  });
});

const select = handler<{ id: string }, State>((e, s) => {
  s.selected = e.id;
});

const setTime = handler<{ value: number }, State>((e, s) => {
  s.cursor = Math.max(0, Math.min(100, e.value));
});

const setBand = handler<{ value: string }, State>((e, s) => {
  if (e.value !== "all") checkBand(e.value);
  s.band = e.value;
});

const layer = handler<{ layer: string; enabled: boolean }, State>((e, s) => {
  if (e.layer === "terrain") s.terrain = e.enabled;
  else if (e.layer === "routes") s.showRoutes = e.enabled;
  else s.propagation = e.enabled;
});

const pan = handler<{ x: number; y: number; scale: number }, State>((e, s) => {
  if (e.scale < 0.75 || e.scale > 5) throw new Error("Invalid viewport scale.");
  s.x = e.x;
  s.y = e.y;
  s.scale = e.scale;
});

const bookmark = handler<
  { id: string; observationId: string; note: string; time: number },
  State
>((e, s) => {
  if (!s.observations.some((o) => o.id === e.observationId)) {
    throw new Error("Choose an existing observation.");
  }
  s.bookmarks.push({
    id: e.id,
    observation_id: e.observationId,
    note: e.note,
    created_at: e.time,
  });
});

const hypothesize = handler<
  { id: string; title: string; narrative: string; time: number },
  State
>((e, s) => {
  s.hypotheses.push({
    id: e.id,
    title: e.title,
    narrative: e.narrative,
    status: "open",
    created_at: e.time,
  });
});

/** Binds the same actions for browser and native clients. */
export default pattern((s: PatternState<State>) => ({
  observations: s.observations,
  routes: s.routes,
  bookmarks: s.bookmarks,
  hypotheses: s.hypotheses,
  cursor: s.cursor,
  band: s.band,
  selected: s.selected,
  terrain: s.terrain,
  propagation: s.propagation,
  showRoutes: s.showRoutes,
  x: s.x,
  y: s.y,
  scale: s.scale,
  started: s.started,
  start: start(s),
  observe: observe(s),
  link: link(s),
  select: select(s),
  setTime: setTime(s),
  setBand: setBand(s),
  layer: layer(s),
  pan: pan(s),
  bookmark: bookmark(s),
  hypothesize: hypothesize(s),
  [TITLE]: "Signal Propagation Atlas",
  [UI]: (
    <cf-vstack>
      <Frame
        observations={s.observations}
        routes={s.routes}
        cursor={s.cursor}
        band={s.band}
        selected={s.selected}
        terrain={s.terrain}
        propagation={s.propagation}
        showRoutes={s.showRoutes}
        x={s.x}
        y={s.y}
        scale={s.scale}
        started={s.started}
        onStart={start(s)}
        onObserve={observe(s)}
        onLink={link(s)}
        onSelect={select(s)}
        onSetTime={setTime(s)}
        onSetBand={setBand(s)}
        onLayer={layer(s)}
        onPan={pan(s)}
      />
      <Fieldbook
        observations={s.observations}
        selected={s.selected}
        bookmarks={s.bookmarks}
        hypotheses={s.hypotheses}
        onBookmark={bookmark(s)}
        onHypothesize={hypothesize(s)}
      />
    </cf-vstack>
  ),
}));
