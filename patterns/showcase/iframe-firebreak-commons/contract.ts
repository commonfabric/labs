/** Shared projection and the events accepted from the frame. */

import type { Principal } from "@commonfabric/pattern-language";

/** The engine attributes each intent to its authenticated crew. */

export interface Intent {
  id: string;
  actorId: Principal;
  turn: number;
  type: string;
  tileId: string;
}

/** The frame receives only these inputs and capabilities. */

export interface Contract {
  inputs: { actions: Intent[]; name: string; color: string; tool: string };
  // deno-lint-ignore ban-types -- the guest asks for identity alone
  self: {};
  verbs: {
    act: { id: string; turn: number; type: string; tileId: string };
    crew: { name: string; color: string; tool: string };
  };
}
