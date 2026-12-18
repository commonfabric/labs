/** Shared projection and the events accepted from the frame. */

/** A module's free transform and its optional connector claim. */

export interface ModuleRow {
  id: string;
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
}

/** The frame receives only these inputs and capabilities. */

export interface Contract {
  inputs: {
    modules: ModuleRow[];
    tool: string;
    accent: string;
    bookmarks: { moduleId: string }[];
    started: boolean;
  };
  verbs: {
    start: void;
    add: {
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
    };
    transform: {
      part: ModuleRow;
      x: number;
      y: number;
      z: number;
      turns: number;
      rotate: boolean;
    };
    snap: {
      part: ModuleRow;
      claim: string;
      connector: string;
      target: string;
      lock: string;
      turns: number;
    };
    bookmark: { moduleId: string; enabled: boolean };
    setTool: { tool: string };
    setAccent: { accent: string };
  };
}
