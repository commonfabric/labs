/** Shared projection and the events accepted from the frame. */

/** A measurement on the shared field. */
export type Observation = {
  id: string;
  label: string;
  x: number;
  y: number;
  observedAt: number;
  strength: number;
  band: string;
};

/** Timed propagation between observations. */
export type Route = {
  id: string;
  fromObservationId: string;
  toObservationId: string;
  departedAt: number;
  duration: number;
  band: string;
};

/** A viewer's private reading list. */

export interface Bookmark {
  id: string;
  observation_id: string;
  note: string;
  created_at: number;
}

/** An interpretation visible across the author's sessions. */

export interface Hypothesis {
  id: string;
  title: string;
  narrative: string;
  status: string;
  created_at: number;
}

/** The frame receives only these inputs and capabilities. */

export interface Contract {
  inputs: {
    observations: Observation[];
    routes: Route[];
    bookmarks: Bookmark[];
    hypotheses: Hypothesis[];
    cursor: number;
    band: string;
    selected: string;
    terrain: boolean;
    propagation: boolean;
    showRoutes: boolean;
    x: number;
    y: number;
    scale: number;
    started: boolean;
  };
  verbs: {
    start: void;
    observe: {
      newId: string;
      label: string;
      x: number;
      y: number;
      observedAt: number;
      strength: number;
      band: string;
    };
    link: {
      newId: string;
      fromObservationId: string;
      toObservationId: string;
      departedAt: number;
      duration: number;
      band: string;
    };
    select: { id: string };
    setTime: { value: number };
    setBand: { value: string };
    layer: { layer: string; enabled: boolean };
    pan: { x: number; y: number; scale: number };
    bookmark: { id: string; observationId: string; note: string; time: number };
    hypothesize: { id: string; title: string; narrative: string; time: number };
  };
}
