/** Connects to a laundry board the way Zofia's view does, and counts. */

import {
  handler,
  type InstanceRef,
  pattern,
  type PatternState,
} from "@commonfabric/pattern-language";

import type { Laundry as ForZofia } from "../zofia/laundry.ts";

type Connected = { laundry?: InstanceRef<ForZofia> };

const connect = handler<{ laundry: InstanceRef<ForZofia> }, Connected>(
  ({ laundry }, state) => {
    state.laundry = laundry;
  },
);

export const ZofiaReader = pattern((state: PatternState<Connected>) => {
  const { laundry } = state;
  return {
    connect: connect(state),
    washes: laundry === undefined ? 0 : laundry.bookings.washes.length,
    places: laundry === undefined ? 0 : laundry.calendar.places.length,
  };
});
