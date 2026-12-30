/** A resource provider for testing Home's registration verbs. */

import { pattern, type PatternState } from "@commonfabric/pattern-language";

/** Status that the test chooses for each instance. */
interface Input {
  /** Availability of the fixture's suggestions. */
  status: "missing" | "unavailable" | "stale" | "fresh";
}

/** Offers a status without a list of cards. */
export const ResourceFixture = pattern((state: PatternState<Input>) => ({
  suggestionsStatus: state.status,
}));
