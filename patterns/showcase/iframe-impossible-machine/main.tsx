/** Collaborative Impossible Machine stores shared edits separately from viewer settings. */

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

import {
  type Contract,
  machineEdgeId,
  type Part,
  type Wire,
} from "./contract.ts";

/** Shared rows and scoped preferences projected into the frame. */
interface State {
  nodes: PerSpace<Default<Part[], []>>;
  edges: PerSpace<Default<Wire[], []>>;
  selected: PerUser<Default<string, "">>;
  tick: PerUser<Default<number, 3>>;
  signals: PerUser<Default<boolean, true>>;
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
      id: "sensor-moonlight",
      label: "Moonlight sensor",
      kind: "sensor",
      x: 70,
      y: 70,
      active: true,
      strength: 0.85,
      operator: "and",
      delaySteps: 1,
      gain: 1,
      offset: 0,
      threshold: 0.6,
    }, {
      id: "sensor-contradiction",
      label: "Contradiction detector",
      kind: "sensor",
      x: 70,
      y: 300,
      active: false,
      strength: 1,
      operator: "and",
      delaySteps: 1,
      gain: 1,
      offset: 0,
      threshold: 0.6,
    }, {
      id: "gate-paradox",
      label: "Paradox gate",
      kind: "gate",
      x: 380,
      y: 180,
      active: false,
      strength: 1,
      operator: "xor",
      delaySteps: 1,
      gain: 1,
      offset: 0,
      threshold: 0.6,
    }, {
      id: "delay-tomorrow",
      label: "Tomorrow loop",
      kind: "delay",
      x: 680,
      y: 65,
      active: false,
      strength: 1,
      operator: "and",
      delaySteps: 2,
      gain: 1,
      offset: 0,
      threshold: 0.6,
    }, {
      id: "transformer-optimism",
      label: "Optimism amplifier",
      kind: "transformer",
      x: 680,
      y: 305,
      active: false,
      strength: 1,
      operator: "and",
      delaySteps: 1,
      gain: 1.2,
      offset: 0.05,
      threshold: 0.6,
    }, {
      id: "actuator-teacup",
      label: "Teacup launcher",
      kind: "actuator",
      x: 990,
      y: 180,
      active: false,
      strength: 1,
      operator: "and",
      delaySteps: 1,
      gain: 1,
      offset: 0,
      threshold: 0.65,
    }]
  ) s.nodes.push(row);
  for (
    const row of [{
      id: "edge:16:sensor-moonlight:12:gate-paradox",
      source: "sensor-moonlight",
      target: "gate-paradox",
    }, {
      id: "edge:20:sensor-contradiction:12:gate-paradox",
      source: "sensor-contradiction",
      target: "gate-paradox",
    }, {
      id: "edge:12:gate-paradox:14:delay-tomorrow",
      source: "gate-paradox",
      target: "delay-tomorrow",
    }, {
      id: "edge:12:gate-paradox:20:transformer-optimism",
      source: "gate-paradox",
      target: "transformer-optimism",
    }, {
      id: "edge:14:delay-tomorrow:15:actuator-teacup",
      source: "delay-tomorrow",
      target: "actuator-teacup",
    }, {
      id: "edge:20:transformer-optimism:15:actuator-teacup",
      source: "transformer-optimism",
      target: "actuator-teacup",
    }]
  ) s.edges.push(row);
  s.started = true;
});

/** Checks both initial settings and edits against the machine controls. */
function checkParameter(key: string, amount: number, operator: string): void {
  if (
    key === "operator" &&
    (operator === "and" || operator === "or" || operator === "xor")
  ) return;
  if (
    (key === "strength" || key === "threshold") && amount >= 0 && amount <= 1
  ) return;
  if (key === "delaySteps" && amount % 1 === 0 && amount >= 1 && amount <= 8) {
    return;
  }
  if (key === "gain" && amount >= -2 && amount <= 3) return;
  if (key === "offset" && amount >= -1 && amount <= 1) return;
  if (key !== "active") throw new Error("Invalid module parameter.");
}

const append = handler<
  {
    newId: string;
    label: string;
    kind: string;
    x: number;
    y: number;
    active: boolean;
    strength: number;
    operator: string;
    delaySteps: number;
    gain: number;
    offset: number;
    threshold: number;
  },
  State
>((e, s) => {
  if (
    e.kind !== "sensor" && e.kind !== "gate" && e.kind !== "delay" &&
    e.kind !== "transformer" && e.kind !== "actuator"
  ) throw new Error("Unknown component.");
  checkParameter("operator", 0, e.operator);
  checkParameter("strength", e.strength, e.operator);
  checkParameter("delaySteps", e.delaySteps, e.operator);
  checkParameter("gain", e.gain, e.operator);
  checkParameter("offset", e.offset, e.operator);
  checkParameter("threshold", e.threshold, e.operator);
  if (e.newId.trim() === "") throw new Error("Choose a module ID.");
  if (s.nodes.some((n) => n.id === e.newId)) {
    throw new Error("Duplicate module.");
  }
  s.nodes.push({
    id: e.newId,
    label: e.label,
    kind: e.kind,
    x: e.x,
    y: e.y,
    active: e.active,
    strength: e.strength,
    operator: e.operator,
    delaySteps: e.delaySteps,
    gain: e.gain,
    offset: e.offset,
    threshold: e.threshold,
  });
});

const move = handler<{ part: Part; x: number; y: number }, State>((e, s) => {
  const n = s.nodes.find((n) => n === e.part);
  if (n !== undefined) {
    n.x = e.x;
    n.y = e.y;
  }
});

const parameter = handler<
  {
    part: Part;
    key: string;
    amount: number;
    active: boolean;
    operator: string;
  },
  State
>((e, s) => {
  const n = s.nodes.find((n) => n === e.part);
  if (n === undefined) throw new Error("Unknown module.");
  checkParameter(e.key, e.amount, e.operator);
  if (e.key === "active") n.active = e.active;
  else if (e.key === "operator") n.operator = e.operator;
  else if (e.key === "strength") n.strength = e.amount;
  else if (e.key === "delaySteps") n.delaySteps = e.amount;
  else if (e.key === "gain") n.gain = e.amount;
  else if (e.key === "offset") n.offset = e.amount;
  else if (e.key === "threshold") n.threshold = e.amount;
  else throw new Error("Unknown parameter.");
});

const wire = handler<{ newId: string; source: string; target: string }, State>(
  (e, s) => {
    if (
      e.newId !== machineEdgeId(e.source, e.target) ||
      e.source === e.target || !s.nodes.some((n) => n.id === e.source) ||
      !s.nodes.some((n) => n.id === e.target) ||
      s.edges.some((w) =>
        w.id === e.newId || (w.source === e.source && w.target === e.target)
      )
    ) throw new Error("Invalid connection.");
    s.edges.push({ id: e.newId, source: e.source, target: e.target });
  },
);

const disconnect = handler<{ wire: Wire }, State>((e, s) => {
  if (s.edges.includes(e.wire)) s.edges.remove(e.wire);
});

const select = handler<{ id: string }, State>((e, s) => {
  s.selected = e.id;
});

const step = handler<{ tick: number }, State>((e, s) => {
  if (e.tick < 0 || e.tick % 1 !== 0 || e.tick > 10000) {
    throw new Error("Choose a whole tick from 0 to 10000.");
  }
  s.tick = e.tick;
});

const show = handler<{ signals: boolean }, State>((e, s) => {
  s.signals = e.signals;
});

/** Binds the same actions for browser and native clients. */
export default pattern((s: PatternState<State>) => ({
  nodes: s.nodes,
  edges: s.edges,
  selected: s.selected,
  tick: s.tick,
  signals: s.signals,
  started: s.started,
  start: start(s),
  append: append(s),
  move: move(s),
  parameter: parameter(s),
  wire: wire(s),
  disconnect: disconnect(s),
  select: select(s),
  step: step(s),
  show: show(s),
  [TITLE]: "Collaborative Impossible Machine",
  [UI]: (
    <Frame
      nodes={s.nodes}
      edges={s.edges}
      selected={s.selected}
      tick={s.tick}
      signals={s.signals}
      started={s.started}
      onStart={start(s)}
      onAppend={append(s)}
      onMove={move(s)}
      onParameter={parameter(s)}
      onWire={wire(s)}
      onDisconnect={disconnect(s)}
      onSelect={select(s)}
      onStep={step(s)}
      onShow={show(s)}
    />
  ),
}));
