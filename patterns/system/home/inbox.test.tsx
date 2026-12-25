/** Checks Home's inbox: what senders may append and what the owner lists. */

import { test, wait } from "@commonfabric/pattern-language/test";

import { InboxFixture } from "./inbox.fixture.tsx";
import { Home } from "./main.tsx";

/** Home admits an offer from a sender and refuses one from a stranger. */
export const home =
  test("admits a sender's offer to Home and refuses a stranger's", (t) => {
    const owner = t.owner("Owner");
    const sender = t.sender("Sender");
    const stranger = t.stranger("Stranger");
    const home = Home({ owner });
    return [
      stranger.sends(home.offer, {
        did: "did:key:a",
        fromName: "Stranger",
        id: "a",
        instance: "root",
        invitationId: "",
        note: "",
        title: "Garden",
      }).refused("not-found"),
      sender.sends(home.offer, {
        did: "did:key:a",
        fromName: "Sender",
        id: "a",
        instance: "root",
        invitationId: "",
        note: "Join us",
        title: "Garden",
      }),
      sender.sends(home.pruneOffers, undefined).refused("not-found"),
      owner.sends(home.pruneOffers, undefined),
      owner.sees(home.blockedSenders, []),
    ];
  });

/** The sender of a listed offer is the event's issuer, not a field it sent. */
export const issuer =
  test("lists each offer under the principal that sent it", (t) => {
    const owner = t.owner("Owner");
    const sender = t.sender("Sender");
    const inbox = InboxFixture({ owner });
    return [
      sender.sends(inbox.offer, {
        did: "did:key:a",
        fromName: "Sender",
        id: "a",
        instance: "root",
        invitationId: "",
        note: "",
        title: "Garden",
      }),
      owner.sees(inbox.listed, [{
        fromName: "Sender",
        fromOwner: false,
        id: "a",
        title: "Garden",
      }]),
      wait({ seconds: 2 }),
      owner.sends(inbox.offer, {
        did: "did:key:b",
        fromName: "Owner",
        id: "b",
        instance: "root",
        invitationId: "",
        note: "",
        title: "Mine",
      }),
      owner.sees(inbox.listed, [{ fromOwner: false }, { fromOwner: true }]),
    ];
  });

/** Every field has a bound, and a field past it refuses the whole offer. */
export const bounds =
  test("refuses an offer with a field past its bound and lists none of it", (t) => {
    const owner = t.owner("Owner");
    const sender = t.sender("Sender");
    const inbox = InboxFixture({ owner });
    return [
      sender.sends(inbox.offer, {
        did: "did:key:a",
        fromName: "Sender",
        id: "a",
        instance: "root",
        invitationId: "",
        note: "",
        title:
          "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx",
      }).refused("handler"),
      sender.sends(inbox.offer, {
        did: "did:key:a",
        fromName:
          "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx",
        id: "a",
        instance: "root",
        invitationId: "",
        note: "",
        title: "Garden",
      }).refused("handler"),
      owner.sees(inbox.listed, []),
      sender.sends(inbox.offer, {
        did: "did:key:a",
        fromName:
          "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx",
        id: "a",
        instance: "root",
        invitationId: "",
        note: "",
        title:
          "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx",
      }),
      owner.sees(inbox.listed, (rows) => rows.length === 1),
    ];
  });

/** A sender's newer offer with the same id replaces its older one. */
export const replaced =
  test("lists only the newest offer for one sender and id", (t) => {
    const owner = t.owner("Owner");
    const sender = t.sender("Sender");
    const inbox = InboxFixture({ owner });
    return [
      sender.sends(inbox.offer, {
        did: "did:key:a",
        fromName: "Sender",
        id: "a",
        instance: "root",
        invitationId: "",
        note: "",
        title: "Garden",
      }),
      wait({ seconds: 2 }),
      sender.sends(inbox.offer, {
        did: "did:key:a",
        fromName: "Sender",
        id: "a",
        instance: "root",
        invitationId: "",
        note: "",
        title: "Garden club",
      }),
      owner.sees(inbox.listed, [{ title: "Garden club" }]),
      owner.sends(inbox.acceptOffer, ({ read }) => ({
        delivery: read(inbox.deliveries)[0],
      })),
      owner.sees(inbox.joins, 0),
      owner.sends(inbox.acceptOffer, ({ read }) => ({
        delivery: read(inbox.open)[0],
      })),
      owner.sees(inbox.joins, 1),
      owner.sees(inbox.listed, []),
    ];
  });

/** One sender has at most three open offers listed, its newest. */
export const cap =
  test("pushes a sender's oldest offer out with its fourth", (t) => {
    const owner = t.owner("Owner");
    const first = t.sender("First");
    const second = t.sender("Second");
    const inbox = InboxFixture({ owner });
    return [
      first.sends(inbox.offer, {
        did: "did:key:a",
        fromName: "First",
        id: "1",
        instance: "root",
        invitationId: "",
        note: "",
        title: "One",
      }),
      wait({ seconds: 2 }),
      first.sends(inbox.offer, {
        did: "did:key:b",
        fromName: "First",
        id: "2",
        instance: "root",
        invitationId: "",
        note: "",
        title: "Two",
      }),
      wait({ seconds: 2 }),
      first.sends(inbox.offer, {
        did: "did:key:c",
        fromName: "First",
        id: "3",
        instance: "root",
        invitationId: "",
        note: "",
        title: "Three",
      }),
      wait({ seconds: 2 }),
      second.sends(inbox.offer, {
        did: "did:key:d",
        fromName: "Second",
        id: "1",
        instance: "root",
        invitationId: "",
        note: "",
        title: "Other",
      }),
      wait({ seconds: 2 }),
      first.sends(inbox.offer, {
        did: "did:key:e",
        fromName: "First",
        id: "4",
        instance: "root",
        invitationId: "",
        note: "",
        title: "Four",
      }),
      owner.sees(inbox.listed, [
        { title: "Two" },
        { title: "Three" },
        { title: "Other" },
        { title: "Four" },
      ]),
    ];
  });

/** A dismissed offer leaves the list and frees its place under the cap. */
export const dismissed =
  test("drops a dismissed offer and lists the sender's older one again", (t) => {
    const owner = t.owner("Owner");
    const sender = t.sender("Sender");
    const inbox = InboxFixture({ owner });
    return [
      sender.sends(inbox.offer, {
        did: "did:key:a",
        fromName: "Sender",
        id: "1",
        instance: "root",
        invitationId: "",
        note: "",
        title: "One",
      }),
      wait({ seconds: 2 }),
      sender.sends(inbox.offer, {
        did: "did:key:b",
        fromName: "Sender",
        id: "2",
        instance: "root",
        invitationId: "",
        note: "",
        title: "Two",
      }),
      wait({ seconds: 2 }),
      sender.sends(inbox.offer, {
        did: "did:key:c",
        fromName: "Sender",
        id: "3",
        instance: "root",
        invitationId: "",
        note: "",
        title: "Three",
      }),
      wait({ seconds: 2 }),
      sender.sends(inbox.offer, {
        did: "did:key:d",
        fromName: "Sender",
        id: "4",
        instance: "root",
        invitationId: "",
        note: "",
        title: "Four",
      }),
      owner.sees(inbox.listed, [
        { title: "Two" },
        { title: "Three" },
        { title: "Four" },
      ]),
      owner.sends(inbox.dismissOffer, ({ read }) => ({
        delivery: read(inbox.open)[2],
      })),
      owner.sees(inbox.listed, [
        { title: "One" },
        { title: "Two" },
        { title: "Three" },
      ]),
    ];
  });

/** Blocking hides a sender's offers until the owner unblocks it. */
export const blocking =
  test("hides a blocked sender's offers until the owner unblocks it", (t) => {
    const owner = t.owner("Owner");
    const blocked = t.sender("Blocked");
    const other = t.sender("Other");
    const inbox = InboxFixture({ owner });
    return [
      blocked.sends(inbox.offer, {
        did: "did:key:a",
        fromName: "Blocked",
        id: "a",
        instance: "root",
        invitationId: "",
        note: "",
        title: "First",
      }),
      owner.sends(inbox.blockSender, ({ read }) => ({
        who: read(inbox.listed)[0].fromPrincipal,
      })),
      owner.sees(inbox.listed, []),
      blocked.sends(inbox.offer, {
        did: "did:key:b",
        fromName: "Blocked",
        id: "b",
        instance: "root",
        invitationId: "",
        note: "",
        title: "Second",
      }),
      other.sends(inbox.offer, {
        did: "did:key:c",
        fromName: "Other",
        id: "c",
        instance: "root",
        invitationId: "",
        note: "",
        title: "Third",
      }),
      owner.sees(inbox.listed, [{ title: "Third" }]),
      owner.sends(inbox.unblockSender, ({ read }) => ({
        who: read(inbox.blockedSenders)[0].who,
      })),
      owner.sees(inbox.blockedSenders, []),
      owner.sees(inbox.listed, (rows) => rows.length === 3),
    ];
  });

/** Pruning removes what the inbox does not list, so unblocking restores none. */
export const pruned =
  test("removes a blocked sender's offers so that unblocking lists none", (t) => {
    const owner = t.owner("Owner");
    const blocked = t.sender("Blocked");
    const inbox = InboxFixture({ owner });
    return [
      blocked.sends(inbox.offer, {
        did: "did:key:a",
        fromName: "Blocked",
        id: "a",
        instance: "root",
        invitationId: "",
        note: "",
        title: "First",
      }),
      owner.sends(inbox.blockSender, ({ read }) => ({
        who: read(inbox.listed)[0].fromPrincipal,
      })),
      blocked.sends(inbox.pruneOffers, undefined).refused("not-found"),
      owner.sends(inbox.pruneOffers, undefined),
      owner.sends(inbox.unblockSender, ({ read }) => ({
        who: read(inbox.blockedSenders)[0].who,
      })),
      owner.sees(inbox.listed, []),
    ];
  });

/** Offers in one second are ordered by when they committed, not by time. */
export const sameSecond =
  test("orders offers sent in the same second by their commits", (t) => {
    const owner = t.owner("Owner");
    const sender = t.sender("Sender");
    const inbox = InboxFixture({ owner });
    return [
      sender.sends(inbox.offer, {
        did: "did:key:a",
        fromName: "Sender",
        id: "a",
        instance: "root",
        invitationId: "",
        note: "",
        title: "Garden",
      }),
      sender.sends(inbox.offer, {
        did: "did:key:a",
        fromName: "Sender",
        id: "a",
        instance: "root",
        invitationId: "",
        note: "",
        title: "Garden club",
      }),
      owner.sees(inbox.listed, [{ title: "Garden club" }]),
      sender.sends(inbox.offer, {
        did: "did:key:b",
        fromName: "Sender",
        id: "2",
        instance: "root",
        invitationId: "",
        note: "",
        title: "Two",
      }),
      sender.sends(inbox.offer, {
        did: "did:key:c",
        fromName: "Sender",
        id: "3",
        instance: "root",
        invitationId: "",
        note: "",
        title: "Three",
      }),
      sender.sends(inbox.offer, {
        did: "did:key:d",
        fromName: "Sender",
        id: "4",
        instance: "root",
        invitationId: "",
        note: "",
        title: "Four",
      }),
      owner.sees(inbox.listed, [
        { title: "Two" },
        { title: "Three" },
        { title: "Four" },
      ]),
    ];
  });

/** A replaced offer does not count toward its sender's cap. */
export const replacedUncounted =
  test("lists an older offer beside three versions of a newer one", (t) => {
    const owner = t.owner("Owner");
    const sender = t.sender("Sender");
    const inbox = InboxFixture({ owner });
    return [
      sender.sends(inbox.offer, {
        did: "did:key:a",
        fromName: "Sender",
        id: "a",
        instance: "root",
        invitationId: "",
        note: "",
        title: "A",
      }),
      sender.sends(inbox.offer, {
        did: "did:key:b",
        fromName: "Sender",
        id: "b",
        instance: "root",
        invitationId: "",
        note: "",
        title: "B1",
      }),
      sender.sends(inbox.offer, {
        did: "did:key:b",
        fromName: "Sender",
        id: "b",
        instance: "root",
        invitationId: "",
        note: "",
        title: "B2",
      }),
      sender.sends(inbox.offer, {
        did: "did:key:b",
        fromName: "Sender",
        id: "b",
        instance: "root",
        invitationId: "",
        note: "",
        title: "B3",
      }),
      owner.sees(inbox.listed, [{ title: "A" }, { title: "B3" }]),
      owner.sends(inbox.pruneOffers, undefined),
      owner.sees(inbox.listed, [{ title: "A" }, { title: "B3" }]),
    ];
  });

/** A stale listing cannot start a join while the sender is blocked. */
export const staleOffer =
  test("accepts a delivery only after unblocking its sender", (t) => {
    const owner = t.owner("Owner");
    const sender = t.sender("Sender");
    const inbox = InboxFixture({ owner });
    return [
      sender.sends(inbox.offer, {
        did: "did:key:a",
        fromName: "Sender",
        id: "a",
        instance: "root",
        invitationId: "invite",
        note: "",
        title: "Garden",
      }),
      owner.sends(inbox.blockSender, ({ read }) => ({
        who: read(inbox.listed)[0].fromPrincipal,
      })),
      owner.sends(inbox.acceptOffer, ({ read }) => ({
        delivery: read(inbox.deliveries)[0],
      })),
      owner.sees(inbox.joins, 0),
      owner.sends(inbox.unblockSender, ({ read }) => ({
        who: read(inbox.blockedSenders)[0].who,
      })),
      owner.sends(inbox.acceptOffer, ({ read }) => ({
        delivery: read(inbox.open)[0],
      })),
      owner.sees(inbox.joins, 1),
      owner.sees(inbox.listed, []),
    ];
  });

/** The newest 24 eligible offers survive a prune across independent senders. */
export const total = test("bounds the whole inbox across senders", (t) => {
  const owner = t.owner("Owner");
  const first = t.sender("First");
  const a = t.sender("A");
  const b = t.sender("B");
  const c = t.sender("C");
  const d = t.sender("D");
  const e = t.sender("E");
  const f = t.sender("F");
  const g = t.sender("G");
  const h = t.sender("H");
  const inbox = InboxFixture({ owner });
  return [
    first.sends(inbox.deliver, { batches: ["oldest"] }),
    a.sends(inbox.deliver, { batches: ["1 2 3"] }),
    b.sends(inbox.deliver, { batches: ["1 2 3"] }),
    c.sends(inbox.deliver, { batches: ["1 2 3"] }),
    d.sends(inbox.deliver, { batches: ["1 2 3"] }),
    e.sends(inbox.deliver, { batches: ["1 2 3"] }),
    f.sends(inbox.deliver, { batches: ["1 2 3"] }),
    g.sends(inbox.deliver, { batches: ["1 2 3"] }),
    h.sends(inbox.deliver, { batches: ["1 2 3"] }),
    owner.sees(
      inbox.listed,
      (rows) => rows.length === 24 && rows[0].id === "1",
    ),
    owner.sends(inbox.acceptOffer, ({ read }) => ({
      delivery: read(inbox.deliveries)[0],
    })),
    owner.sees(inbox.joins, 0),
    owner.sends(inbox.pruneOffers, undefined),
    owner.sees(inbox.listed, (rows) => rows.length === 24),
    owner.sees(inbox.deliveries, (rows) => rows.length === 24),
  ];
});

/** A long history of replacements still lets the owner read and prune. */
export const many = test("prunes four hundred repeated offers", (t) => {
  const owner = t.owner("Owner");
  const sender = t.sender("Sender");
  const inbox = InboxFixture({ owner });
  return [
    sender.sends(inbox.deliver, {
      batches: [
        "1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20",
        "1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20",
        "1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20",
        "1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20",
        "1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20",
        "1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20",
        "1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20",
        "1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20",
        "1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20",
        "1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20",
        "1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20",
        "1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20",
        "1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20",
        "1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20",
        "1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20",
        "1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20",
        "1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20",
        "1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20",
        "1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20",
        "1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20",
      ],
    }),
    owner.sees(inbox.listed, [{ id: "18" }, { id: "19" }, { id: "20" }]),
    owner.sends(inbox.pruneOffers, undefined),
    owner.sees(inbox.deliveries, (rows) => rows.length === 3),
  ];
});
