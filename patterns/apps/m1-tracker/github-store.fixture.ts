/**
 * Minimal compiled-row fixture matching CFS's `cf-github-store` contract
 * (`available` + `pullRequestItems` singleton array over `PerUser<Private<...>>`
 * state, plus `publish` and `unavailable` verbs).
 */

import {
  type Confidential,
  type CurrentPrincipal,
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerUser,
} from "@commonfabric/pattern-language";
import type { GithubStorePr } from "./types.ts";

type Private<T> = Confidential<
  T,
  readonly [{
    type: "https://commonfabric.org/cfc/atom/User";
    subject: CurrentPrincipal;
  }]
>;

interface StoredPrRow {
  item: GithubStorePr;
}

interface FixtureState {
  available: PerUser<Private<Default<boolean, false>>>;
  rows: PerUser<Private<Default<StoredPrRow[], []>>>;
}

const publish = handler<{ rows: GithubStorePr[] }, FixtureState>(
  ({ rows }, state) => {
    for (const existing of state.rows) state.rows.remove(existing);
    for (const row of rows) state.rows.push({ item: row });
    state.available = true;
  },
);

const unavailable = handler<void, FixtureState>((_, state) => {
  for (const existing of state.rows) state.rows.remove(existing);
  state.available = false;
});

export const GithubStoreFixture = pattern(
  (state: PatternState<FixtureState>) => {
    // Shared computation before return exports a singleton Array value that
    // late-bound `InstanceRef<GithubStoreView>` consumers can project directly.
    const pullRequestItems = state.rows.map((row) => row.item);
    return {
      available: state.available,
      prCount: pullRequestItems.length,
      publish: publish(state),
      pullRequestItems,
      unavailable: unavailable(state),
    };
  },
);
