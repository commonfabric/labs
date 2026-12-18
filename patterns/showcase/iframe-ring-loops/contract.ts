/** Shared projection and the events accepted from the frame. */

import type { Principal } from "@commonfabric/pattern-language";

/** A sixteenth note in a single lane. */

export interface Note {
  ring: string;
  step: number;
  lane: number;
  color: string;
  agentName: string;
  author?: Principal;
}

/** Transient pointer, transport and the latest pad strike. */

export interface Jam {
  name: string;
  color: string;
  x: number;
  y: number;
  pointing: boolean;
  step: number;
  at: number;
  bpm: number;
  pressId: number;
  ring: string;
  lane: number;
}

/** The frame receives only these inputs and capabilities. */

export interface Contract {
  inputs: {
    notes: Note[];
    tempoBpm: number;
    volume: number;
    color: string;
    muted: { ringId: string }[];
    started: boolean;
  };
  // deno-lint-ignore ban-types -- the guest asks for identity alone
  self: {};
  presence: { jam: Jam };
  verbs: {
    start: void;
    addNote: {
      ring: string;
      step: number;
      lane: number;
      by: string;
      color: string;
    };
    removeNote: { ring: string; step: number; lane: number };
    clearNotes: { ring: string };
    setTempo: { bpm: number };
    setVolume: { volume: number };
    setColor: { color: string };
    mute: { ring: string; muted: boolean };
  };
}
