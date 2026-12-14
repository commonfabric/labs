// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Installation binds a team while leaving the per-use inputs open. */

// deno-lint-ignore cf-package/no-self-import -- This survey exercises the public authoring entry point.
import {
  handler,
  type InstanceRef,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

import type { InstallTarget, Team } from "./interfaces.ts";
import { OfferHelp } from "./offer-help.tsx";

/** Live references chosen for this installation. */
interface Input {
  /** Destination that admits the acting principal. */
  chat: InstanceRef<InstallTarget>;

  /** Group that can accept offers. */
  team: InstanceRef<Team>;
}

const install = handler<void, Input>((_, { team, chat }) => {
  // RULING-PENDING(CORE-102) The destination checks the acting participant.
  chat.install({ name: "Offer help", kind: OfferHelp.bind({ team }) });
});

/** Installs a configured reference without opening a draft. */
export const Installer = pattern((state: PatternState<Input>) => ({
  install: install(state),
  [UI]: (
    <button type="button" onClick={install(state)}>Install Offer help</button>
  ),
}));
