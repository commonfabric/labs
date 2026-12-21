/** Source fixtures shared with the native compiler's type agreement test. */

import type { Probe } from "./plain-module.ts";

/** A trusted entry module and its optional plain JavaScript observations. */
export interface HarnessFixture {
  /** Source of the entry module. */
  readonly source: string;

  /** Virtual entry path, which defaults to `/fixture.tsx`. */
  readonly file?: string;

  /** Other modules keyed by virtual path. */
  readonly modules?: Readonly<Record<string, string>>;

  /** Observations for sources that can run in plain JavaScript. */
  readonly probes?: readonly Probe[];
}
