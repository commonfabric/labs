/** Checks which rooms and outcomes repeated room creation leaves behind. */

import { test } from "@commonfabric/pattern-language/test";

import { Delivery } from "./starts.fixture.tsx";

/** The shell can deliver one completion twice after a lost reply. */
export const retry =
  test("lists one room when its completion is delivered twice", (t) => {
    const ada = t.owner("Ada");
    const manager = Delivery({
      proposals: [{ session: 0, title: "Garden", direct: false }],
    });
    return [
      ada.sends(manager.prepareNext, undefined),
      ada.sends(manager.created, {
        root: "cf://localhost/one/~root",
        subjects: [],
      }),
      ada.sends(manager.created, {
        root: "cf://localhost/one/~root",
        subjects: [],
      }),
      ada.sees(manager.rooms, [{ title: "Garden", direct: false }]),
      ada.sees(manager.requests, [{ root: "cf://localhost/one/~root" }]),
      ada.sees(manager.startOutcomes, [{ root: "cf://localhost/one/~root" }]),
    ];
  });

/** A session lists its newest start first, whatever another tab does between. */
export const interleaved =
  test("keeps two tabs' starts apart when they alternate", (t) => {
    const ada = t.owner("Ada");
    const laptop = ada.session("Laptop");
    const manager = Delivery({
      proposals: [{ session: 0, title: "Garden", direct: false }],
    });
    return [
      ada.sends(manager.prepareNext, undefined),
      ada.sends(manager.created, {
        root: "cf://localhost/one/~root",
        subjects: [],
      }),
      laptop.sends(manager.prepareNext, undefined),
      laptop.sends(manager.created, {
        root: "cf://localhost/two/~root",
        subjects: [],
      }),
      ada.sends(manager.prepareNext, undefined),
      ada.sends(manager.created, {
        root: "cf://localhost/three/~root",
        subjects: [],
      }),
      ada.sees(manager.requests, [
        { root: "cf://localhost/one/~root" },
        { root: "cf://localhost/two/~root" },
        { root: "cf://localhost/three/~root" },
      ]),
      ada.sees(manager.startOutcomes, [
        { root: "cf://localhost/three/~root" },
        { root: "cf://localhost/one/~root" },
      ]),
      laptop.sees(manager.rooms, [
        { title: "Garden" },
        { title: "Garden" },
        { title: "Garden" },
      ]),
      laptop.sees(manager.startOutcomes, [{
        root: "cf://localhost/two/~root",
      }]),
    ];
  });
