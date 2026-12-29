/** Exercises profile identity, the public roster and changes of authority. */

import { button, field, test } from "@commonfabric/pattern-language/test";

import { ProfileFixture as Profile } from "./profile.fixture.tsx";
import Lobby from "./main.tsx";

/** A matching Home profile and a typed fallback can share a label. */
export const arrivals =
  test("joins once per principal and leaves independently", (t) => {
    const a = t.owner("Ada");
    const b = t.writer("Ben");
    const r = t.reader("Reader");
    const card = Profile({});
    const l = Lobby({ profile: card });
    return [
      a.sends(card.rename, { displayName: " Alex " }),
      a.sees(l.everyoneIsAdmin, true),
      a.sees(l.currentUserIsAdmin, false),
      b.lacks(button("Join lobby", l)),
      b.sends(l.join, { name: "  " }).refused("handler"),
      a.presses(button("Join lobby", l)),
      a.lacks(button("Join lobby", l)),
      a.sends(l.join, { name: "Other" }),
      a.sees(l.participantCount, 1),
      b.fills(field("Display name", l), "Alex"),
      b.presses(button("Join lobby", l)),
      r.sees(l.participants, [{ name: "Alex", isAdmin: true }, {
        name: "Alex",
        isAdmin: true,
      }]),
      r.lacks(button("Join lobby", l)),
      r.sends(l.join, { name: "Reader" }).refused("role"),
      b.presses(button("Leave lobby", l)),
      a.sees(l.joined, true),
      b.sees(l.joined, false),
      b.sends(l.join, { name: "Ben" }),
      a.sees(l.allParticipants, [{ name: "Alex" }, { name: "Ben" }]),
      b.presses(button("Remove Alex", l)),
      a.sees(l.joined, false),
    ];
  });

/** Every admin operation rechecks the issuer and current roles. */
export const policy =
  test("protects the last explicit admin and supports transfer", (t) => {
    const a = t.owner("Ada");
    const b = t.writer("Ben");
    const l = Lobby({});
    return [
      a.sends(l.join, { name: "Ada" }),
      b.sends(l.setEveryoneIsAdmin, { everyoneIsAdmin: false }).refused(
        "handler",
      ),
      b.sends(l.join, { name: "Ben" }),
      a.sends(l.setEveryoneIsAdmin, { everyoneIsAdmin: false }).refused(
        "evidence",
      ),
      a.sees(l.everyoneIsAdmin, true),
      a.presses(button("Use explicit admins")),
      a.sees(l.currentUserIsAdmin, true),
      b.sees(l.currentUserIsAdmin, false),
      b.lacks(button("Remove Ada")),
      b.lacks(button("Make everyone admin")),
      b.sends(
        l.removeParticipant,
        ({ read }) => ({ person: read(l.roster)[0] }),
      ).refused("handler"),
      b.sends(
        l.toggleParticipantAdmin,
        ({ read }) => ({ person: read(l.roster)[1] }),
      ).refused("handler"),
      b.sends(l.setEveryoneIsAdmin, { everyoneIsAdmin: true }).refused(
        "handler",
      ),
      b.sends(l.reopen, undefined).refused("role"),
      a.sends(l.reopen, undefined).refused("evidence"),
      a.sends(
        l.toggleParticipantAdmin,
        ({ read }) => ({ person: read(l.roster)[1] }),
      ).refused("evidence"),
      b.sees(l.currentUserIsAdmin, false),
      a.presses(button("Promote Ben")),
      b.sees(l.currentUserIsAdmin, true),
      b.sends(
        l.removeParticipant,
        ({ read }) => ({ person: read(l.roster)[0] }),
      ).refused("evidence"),
      a.sends(l.leave, undefined).refused("evidence"),
      a.sees(l.joined, true),
      b.presses(button("Remove Ada")),
      a.sends(l.join, { name: "Ada" }),
      a.sees(l.currentUserIsAdmin, false),
      b.sends(
        l.toggleParticipantAdmin,
        ({ read }) => ({ person: read(l.roster)[0] }),
      ).refused("handler"),
      b.presses(button("Leave lobby")),
      b.sends(l.join, { name: "Ben" }),
      b.sees(l.currentUserIsAdmin, true),
      b.presses(button("Make everyone admin")),
      a.sees(l.everyoneIsAdmin, true),
      b.presses(button("Use explicit admins")),
      a.presses(button("Reopen lobby")),
      b.sees(l.everyoneIsAdmin, true),
    ];
  });

/** An open lobby still requires a current participant for administration. */
export const bootstrap =
  test("gives the first explicit role to a joined writer", (t) => {
    const a = t.owner("Ada");
    const b = t.writer("Ben");
    const c = t.writer("Cia");
    const stranger = t.stranger("Stranger");
    const l = Lobby({});
    return [
      b.sends(l.join, { name: "Ben" }),
      stranger.sends(l.join, { name: "Stranger" }).refused("not-found"),
      c.sends(
        l.removeParticipant,
        ({ read }) => ({ person: read(l.roster)[0] }),
      ).refused("handler"),
      c.sends(l.join, { name: "Cia" }),
      b.presses(button("Use explicit admins")),
      a.sees(l.participants, [{ name: "Ben", isAdmin: true }, {
        name: "Cia",
        isAdmin: false,
      }]),
      b.presses(button("Promote Cia")),
      c.presses(button("Demote Ben")),
      b.lacks(button("Remove Cia")),
      c.presses(button("Leave lobby")),
      a.presses(button("Reopen lobby")),
      b.presses(button("Use explicit admins")),
      b.sees(l.currentUserIsAdmin, true),
    ];
  });
