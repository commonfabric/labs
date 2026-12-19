/** Orbital Salvage Yard stores shared edits separately from viewer settings. */

import {
  type Default,
  guest,
  handler,
  pattern,
  type PatternState,
  type PerSpace,
  type PerUser,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

import type { Contract, ModuleRow } from "./contract.ts";

/** Shared rows and scoped preferences projected into the frame. */
interface State {
  modules: PerSpace<Default<ModuleRow[], []>>;
  tool: PerUser<Default<string, "move">>;
  accent: PerUser<Default<string, "#f4b860">>;
  bookmarks: PerUser<Default<{ moduleId: string }[], []>>;
  started: PerSpace<Default<boolean, false>>;
}

const Frame = guest<Contract>({
  document: "./guest.html",
  script: "./guest.js",
});

const start = handler<void, State>((_, s) => {
  if (s.started) return;
  for (
    const row of [{
      id: "module-junction-nine",
      label: "Junction Nine",
      kind: "hub",
      x: 0,
      y: 1.2,
      z: 0,
      turns: 0,
      red: 0.27,
      green: 0.43,
      blue: 0.52,
      claim: "",
      connector: "",
      target: "",
      lock: "",
    }, {
      id: "module-cargo-kestrel",
      label: "Kestrel Cargo Spine",
      kind: "cargo",
      x: 5,
      y: 1.2,
      z: 0,
      turns: 0,
      red: 0.64,
      green: 0.36,
      blue: 0.17,
      claim: "",
      connector: "",
      target: "",
      lock: "",
    }, {
      id: "module-habitat-morrow",
      label: "Morrow Habitat",
      kind: "habitat",
      x: 0,
      y: 1.2,
      z: 5,
      turns: 0,
      red: 0.29,
      green: 0.53,
      blue: 0.42,
      claim: "",
      connector: "",
      target: "",
      lock: "",
    }, {
      id: "module-solar-rig-amber",
      label: "Amber Solar Rig",
      kind: "solar",
      x: -5,
      y: 1.2,
      z: 0,
      turns: 0,
      red: 0.32,
      green: 0.39,
      blue: 0.66,
      claim: "",
      connector: "",
      target: "",
      lock: "",
    }]
  ) s.modules.push(row);
  s.started = true;
});

/** Module rotations advance in whole quarter turns. */
function checkTurns(turns: number): void {
  if (Math.floor(turns) !== turns) throw new Error("Use whole quarter turns.");
}

const add = handler<
  {
    newId: string;
    label: string;
    kind: string;
    x: number;
    y: number;
    z: number;
    turns: number;
    red: number;
    green: number;
    blue: number;
    claim: string;
    connector: string;
    target: string;
    lock: string;
  },
  State
>((e, s) => {
  checkTurns(e.turns);
  if (e.newId.trim() === "") throw new Error("Enter a module ID.");
  if (
    e.kind !== "hub" && e.kind !== "cargo" && e.kind !== "solar" &&
    e.kind !== "relay" && e.kind !== "habitat"
  ) throw new Error("Unknown module kind.");
  if (
    e.claim !== "" || e.connector !== "" || e.target !== "" || e.lock !== ""
  ) {
    throw new Error("Add the module before attaching it.");
  }
  if (s.modules.some((m) => m.id === e.newId)) {
    throw new Error("Duplicate module.");
  }
  s.modules.push({
    id: e.newId,
    label: e.label,
    kind: e.kind,
    x: e.x,
    y: e.y,
    z: e.z,
    turns: e.turns,
    red: e.red,
    green: e.green,
    blue: e.blue,
    claim: e.claim,
    connector: e.connector,
    target: e.target,
    lock: e.lock,
  });
});

const transform = handler<
  {
    part: ModuleRow;
    x: number;
    y: number;
    z: number;
    turns: number;
    rotate: boolean;
  },
  State
>((e, s) => {
  checkTurns(e.turns);
  const m = s.modules.find((m) => m === e.part);
  if (m !== undefined) {
    if (!e.rotate || m.claim !== "") {
      m.x = e.x;
      m.y = e.y;
      m.z = e.z;
    }
    if (e.rotate || m.claim !== "") m.turns = e.turns;
    m.claim = "";
  }
});

/** Tests a connector against the sockets on that kind of module. */
function hasConnector(kind: string, id: string): boolean {
  if (kind === "hub") {
    return id === "north-lock" || id === "south-lock" || id === "east-lock" ||
      id === "west-lock";
  }
  if (kind === "cargo") return id === "port-lock" || id === "starboard-lock";
  if (kind === "habitat") return id === "aft-lock" || id === "fore-lock";
  if (kind === "solar") return id === "truss-lock";
  return kind === "relay" && id === "base-lock";
}

const snap = handler<
  {
    part: ModuleRow;
    claim: string;
    connector: string;
    target: string;
    lock: string;
    turns: number;
  },
  State
>((e, s) => {
  checkTurns(e.turns);
  const m = s.modules.find((m) => m === e.part);
  const target = s.modules.find((t) => t.id === e.target);
  if (
    m === undefined || target === undefined || m.id === e.target ||
    e.claim.trim() === "" ||
    !hasConnector(m.kind, e.connector) || !hasConnector(target.kind, e.lock)
  ) throw new Error("Choose connectors on two different modules.");
  m.claim = e.claim;
  m.connector = e.connector;
  m.target = e.target;
  m.lock = e.lock;
  m.turns = e.turns;
});

const bookmark = handler<{ moduleId: string; enabled: boolean }, State>(
  (e, s) => {
    if (e.moduleId.trim() === "") throw new Error("Enter a module ID.");
    const old = s.bookmarks.find((b) => b.moduleId === e.moduleId);
    if (old === undefined && e.enabled) {
      s.bookmarks.push({ moduleId: e.moduleId });
    } else if (old !== undefined && !e.enabled) s.bookmarks.remove(old);
  },
);

const setTool = handler<{ tool: string }, State>((e, s) => {
  s.tool = e.tool;
});

const setAccent = handler<{ accent: string }, State>((e, s) => {
  s.accent = e.accent;
});

/** Binds the same actions for browser and native clients. */
export default pattern((s: PatternState<State>) => ({
  modules: s.modules,
  tool: s.tool,
  accent: s.accent,
  bookmarks: s.bookmarks,
  started: s.started,
  start: start(s),
  add: add(s),
  transform: transform(s),
  snap: snap(s),
  bookmark: bookmark(s),
  setTool: setTool(s),
  setAccent: setAccent(s),
  [TITLE]: "Orbital Salvage Yard",
  [UI]: (
    <Frame
      modules={s.modules}
      tool={s.tool}
      accent={s.accent}
      bookmarks={s.bookmarks}
      started={s.started}
      onStart={start(s)}
      onAdd={add(s)}
      onTransform={transform(s)}
      onSnap={snap(s)}
      onBookmark={bookmark(s)}
      onSetTool={setTool(s)}
      onSetAccent={setAccent(s)}
    />
  ),
}));
