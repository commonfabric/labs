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

/** The shell can finish a creation long after its proposal was discarded. */
export const resumed =
  test("gives a resumed creation the title of its own proposal", (t) => {
    const ada = t.owner("Ada");
    const bea = t.writer("Bea");
    const contact = Delivery({
      proposals: [{
        session: 0,
        title: "Bea",
        direct: true,
        recipient: bea,
      }],
    });
    const manager = Delivery({});
    return [
      ada.sends(manager.propose, { title: "Garden" }),
      ada.sends(
        manager.propose,
        ({ read }) => ({
          title: "Direct chat",
          recipient: read(contact.recipient),
        }),
      ),
      ada.sends(manager.propose, { title: "Kitchen" }),
      ada.sends(
        manager.created,
        {
          root: "cf://localhost/garden/~root",
          subjects: [],
          texts: [{ id: 1, value: "Garden" }],
        },
      ),
      ada.sees(manager.rooms, [{ title: "Garden", direct: false }]),
      ada.sees(manager.proposed, "Kitchen"),
      ada.sends(
        manager.created,
        ({ read }) => ({
          root: "cf://localhost/direct/~root",
          subjects: [{ role: "writer", subject: read(contact.recipient) }],
          texts: [{ id: 1, value: "Direct chat" }],
        }),
      ),
      ada.sends(
        manager.created,
        {
          root: "cf://localhost/kitchen/~root",
          subjects: [],
          texts: [{ id: 1, value: "Kitchen" }],
        },
      ),
      ada.sees(manager.rooms, [
        { title: "Garden", direct: false },
        { title: "Direct chat", direct: true },
        { title: "Kitchen", direct: false },
      ]),
      ada.sees(manager.proposed, undefined),
    ];
  });

export const repeated =
  test("lists each creation of proposals with the same title", (t) => {
    const ada = t.owner("Ada");
    const manager = Delivery({});
    return [
      ada.sends(manager.propose, { title: "Garden" }),
      ada.sends(manager.propose, { title: "Garden" }),
      ada.sends(manager.created, {
        root: "cf://localhost/first/~root",
        subjects: [],
        texts: [{ id: 1, value: "Garden" }],
      }),
      ada.sends(manager.created, {
        root: "cf://localhost/second/~root",
        subjects: [],
        texts: [{ id: 1, value: "Garden" }],
      }),
      ada.sees(manager.rooms, [
        { title: "Garden", direct: false },
        { title: "Garden", direct: false },
      ]),
    ];
  });
