/** Shared projection and the events accepted from the frame. */

/** Returns the stable logical identity for one directed machine wire. */
export function machineEdgeId(source: string, target: string): string {
  return `edge:${source.length}:${source}:${target.length}:${target}`;
}

/** One draggable component and its signal parameters. */

export interface Part {
  id: string;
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
}

/** A directed wire between components. */

export interface Wire {
  id: string;
  source: string;
  target: string;
}

/** The frame receives only these inputs and capabilities. */

export interface Contract {
  inputs: {
    nodes: Part[];
    edges: Wire[];
    selected: string;
    tick: number;
    signals: boolean;
    started: boolean;
  };
  verbs: {
    start: void;
    append: {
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
    };
    move: { part: Part; x: number; y: number };
    parameter: {
      part: Part;
      key: string;
      amount: number;
      active: boolean;
      operator: string;
    };
    wire: { newId: string; source: string; target: string };
    disconnect: { wire: Wire };
    select: { id: string };
    step: { tick: number };
    show: { signals: boolean };
  };
}
