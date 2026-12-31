/** Checks Home's owner-only directory and membership views. */

import { button, control, test } from "@commonfabric/pattern-language/test";

import { ProfileFixture as Profile } from "./profile.fixture.tsx";
import { Home } from "./main.tsx";
import { ResourceFixture } from "./resources.fixture.tsx";

/** Only the Home owner registers and reads the resources reference. */
export const resources = test("offers resources only to the owner", (t) => {
  const owner = t.owner("Owner");
  const guest = t.writer("Guest");
  const home = Home({ owner });
  const first = ResourceFixture({ status: "fresh" });
  const second = ResourceFixture({ status: "stale" });
  return [
    owner.sees(home.resources, undefined),
    owner.sends(home.setResources, { provider: first }),
    owner.sees(home.resources, first),
    guest.sees(home.resources, undefined),
    guest.sends(home.setResources, { provider: second }).refused("role"),
    guest.sends(home.setResources, {}).refused("role"),
    owner.sees(home.resources, first),
    owner.sends(home.setResources, { provider: second }),
    owner.sees(home.resources, second),
    owner.sends(home.setResources, {}),
    owner.sees(home.resources, undefined),
  ];
});

export const agentRequests =
  test("shows only the owner the progress of a run", (t) => {
    const owner = t.owner("Owner");
    const visitor = t.writer("Visitor");
    const home = Home({ owner });
    return [
      visitor.sends(home.announceAgent, {
        queue: "queue",
        space: "origin",
        requestId: "job",
        status: "pending",
      }).refused("role"),
      owner.sends(home.announceAgent, {
        queue: "queue",
        space: "origin",
        requestId: "job",
        status: "pending",
      }),
      owner.presses(control("tab", "Agent runs", home)),
      owner.sees(home.agentRuns, [{ requestId: "job", status: "pending" }]),
      owner.sees(home.agentNotices, []),
      visitor.lacks(control("tab", "Agent runs", home)),
      visitor.sees(home.agentNotices, []),
      visitor.sees(home.agentRuns, []),
      owner.sends(home.announceAgent, {
        queue: "queue",
        space: "origin",
        requestId: "job",
        status: "claimed",
      }),
      owner.sees(home.agentRuns, [{ requestId: "job", status: "claimed" }]),
      owner.sees(home.agentNotices, []),
      owner.sends(home.announceAgent, {
        queue: "queue",
        space: "origin",
        requestId: "job",
        status: "completed",
      }),
      owner.sees(home.agentRuns, [{
        queue: "queue",
        space: "origin",
        requestId: "job",
        status: "completed",
      }]),
    ];
  });

export const installedNotice =
  test("clears an installed notice when its run ends", (t) => {
    const owner = t.owner("Owner");
    const home = Home({
      owner,
      agentNotices: [{ requestId: "job", space: "origin", queue: "queue" }],
    });
    return [
      owner.sees(home.agentNotices, [{ requestId: "job" }]),
      owner.sends(home.announceAgent, {
        queue: "queue",
        space: "origin",
        requestId: "job",
        status: "completed",
      }),
      owner.sees(home.agentNotices, []),
      owner.sees(home.agentRuns, [{ requestId: "job", status: "completed" }]),
    ];
  });

/** A canceled run stays findable until the requester removes its request. */
export const agentRemoval =
  test("lists a canceled run until its request is removed", (t) => {
    const owner = t.owner("Owner");
    const visitor = t.writer("Visitor");
    const home = Home({
      owner,
      agentNotices: [{ requestId: "job", space: "origin", queue: "initial" }],
    });
    return [
      owner.sends(home.announceAgent, {
        queue: "queue",
        space: "origin",
        requestId: "job",
        status: "claimed",
      }),
      owner.sees(home.agentRuns, [{ status: "claimed" }]),
      owner.sees(home.agentNotices, [{ requestId: "job", queue: "queue" }]),
      owner.sends(home.announceAgent, {
        queue: "queue",
        space: "origin",
        requestId: "job",
        status: "canceled",
      }),
      owner.sends(home.announceAgent, {
        queue: "queue",
        space: "origin",
        requestId: "job",
        status: "claimed",
      }),
      owner.sees(home.agentRuns, [{ queue: "queue", status: "canceled" }]),
      owner.sees(home.agentNotices, []),
      visitor.sends(home.announceAgent, {
        queue: "queue",
        space: "origin",
        requestId: "job",
        status: "removed",
      }).refused("role"),
      owner.sends(home.announceAgent, {
        queue: "queue",
        space: "origin",
        requestId: "job",
        status: "removed",
      }),
      owner.sees(home.agentRuns, []),
      owner.sends(home.announceAgent, {
        queue: "queue",
        space: "origin",
        requestId: "job",
        status: "removed",
      }),
      owner.sees(home.agentRuns, []),
    ];
  });

/** Directory names are independent of the membership and identity. */
export const rename =
  test("keeps names separate for two spaces sharing a label", (t) => {
    const owner = t.owner("Owner");
    const visitor = t.writer("Visitor");
    const home = Home({
      owner,
      spaces: [
        {
          did: "did:key:a",
          name: "Bakery",
          membershipId: "first",
          role: "writer",
        },
        {
          did: "did:key:b",
          name: "Bakery",
          membershipId: "second",
          role: "reader",
        },
      ],
    });
    return [
      owner.sees(home.spaces, [{
        did: "did:key:a",
        name: "Bakery",
        membershipId: "first",
        role: "writer",
      }, {
        did: "did:key:b",
        name: "Bakery",
        membershipId: "second",
        role: "reader",
      }]),
      visitor.sees(home.spaces, []),
      visitor.sends(home.renameSpace, { did: "did:key:a", name: "Stolen" })
        .refused("handler"),
      owner.sees(home.spaces, [{ name: "Bakery" }, { name: "Bakery" }]),
      owner.sends(home.renameSpace, { did: "did:key:a", name: "Kitchen" }),
      owner.sees(home.spaces, [{
        did: "did:key:a",
        name: "Kitchen",
        membershipId: "first",
        role: "writer",
      }, {
        did: "did:key:b",
        name: "Bakery",
        membershipId: "second",
        role: "reader",
      }]),
    ];
  });

/** Adoption merges the local label into the existing membership. */
export const adoption =
  test("reserves adopting a legacy label for the Home owner", (t) => {
    const owner = t.owner("Owner");
    const visitor = t.writer("Visitor");
    const home = Home({
      owner,
      directory: [{ label: "Home" }],
      spaces: [
        { did: "", name: "Garden", membershipId: "", role: "" },
        {
          did: "did:key:g",
          name: "Yard",
          membershipId: "first",
          role: "writer",
        },
      ],
    });
    return [
      visitor.lacks(button("Yard", home)),
      visitor.sends(home.adoptSpace, { name: "Garden", did: "did:key:g" })
        .refused("handler"),
      owner.sees(home.spaces, [{
        did: "did:key:g",
        name: "Yard",
        membershipId: "first",
        role: "writer",
      }]),
      owner.sends(home.adoptSpace, { name: "Garden", did: "did:key:g" }),
      owner.sees(home.spaces, [{
        did: "did:key:g",
        name: "Garden",
        membershipId: "first",
        role: "writer",
      }]),
      owner.lacks(button("Remove space", home)),
      owner.presses(button("Garden", home)),
      owner.presses(button("Close", home)),
      visitor.sees(home.spaces, []),
    ];
  });

/** The favorite holds a link to the original task. */
export const favorites =
  test("removes a favorite without deleting the task", (t) => {
    const owner = t.owner("Owner");
    const visitor = t.writer("Visitor");
    const home = Home({
      owner,
      directory: [{ label: "Home" }],
      spaces: [{
        did: "did:key:a",
        name: "Bakery",
        membershipId: "a",
        role: "writer",
      }],
      pieces: [{
        did: "did:key:a",
        title: "Bake",
        summary: "Bread",
        task: true,
        done: false,
      }],
    });
    return [
      owner.presses(button("Bakery", home)),
      owner.presses(button("Complete", home)),
      owner.presses(button("Favorite", home)),
      owner.presses(button("Favorite", home)),
      owner.presses(control("tab", "Favorites", home)),
      visitor.lacks(button("Remove", home)),
      owner.presses(button("Remove", home)),
      owner.lacks(button("Remove", home)),
      owner.presses(control("tab", "Spaces", home)),
      owner.presses(button("Reopen", home)),
      owner.presses(button("Favorite", home)),
      owner.presses(control("tab", "Favorites", home)),
      owner.presses(button("Remove", home)),
      owner.lacks(button("Remove", home)),
    ];
  });

/** Owner binding alone creates no rows or pending membership changes. */
export const empty =
  test("starts with an empty directory and refuses unauthorized joins", (t) => {
    const owner = t.owner("Owner");
    const visitor = t.writer("Visitor");
    const home = Home({ owner });
    return [
      owner.sees(home.spaces, []),
      owner.sees(home.pendingRuns, []),
      owner.sees(home.activeOffers, []),
      visitor.sends(home.join, {
        did: "did:key:b",
        instance: "room",
        invitationId: "invite",
        needsSecret: false,
      }).refused("handler"),
      owner.sees(home.pendingRuns, []),
      owner.sends(home.leave, {
        did: "did:key:b",
        instance: "room",
        membershipId: "wrong",
      }).refused("handler"),
      owner.sees(home.pendingRuns, []),
      owner.sees(home.spaces, []),
    ];
  });

/** Profile spaces stay synced across Home sessions and default to the first active one. */
export const profile =
  test("shares profile space changes across Home sessions", (t) => {
    const owner = t.owner("Owner");
    const second = owner.session("Other tab");
    const visitor = t.writer("Visitor");
    const ada = Profile({});
    const bea = Profile({});
    const home = Home({ owner, directory: [{ label: "Home" }] });
    return [
      owner.sends(ada.rename, { displayName: "Ada" }),
      owner.sends(bea.rename, { displayName: "Bea" }),
      owner.presses(control("tab", "Agent runs", home)),
      owner.presses(control("tab", "Chats", home)),
      owner.lacks(button("Retire", home)),
      owner.presses(control("tab", "Profile", home)),
      visitor.lacks(button("Retire", home)),
      owner.sees(home.profile, undefined),
      visitor.sends(home.addProfile, {
        root: "cf://localhost/ada/~root",
        target: ada,
      }).refused("role"),
      owner.sends(home.addProfile, {
        root: "cf://localhost/ada/~root",
        target: ada,
      }),
      owner.sees(home.profile, ada),
      owner.sends(home.addProfile, {
        root: "cf://localhost/bea/~root",
        target: bea,
      }),
      owner.sees(home.profile, ada),
      owner.presses(button("Retire", home)),
      second.presses(control("tab", "Profile", home)),
      second.presses(button("Restore", home)),
      owner.presses(button("Set default", home)),
      second.sees(home.profile, bea),
      visitor.sees(home.profile, undefined),
    ];
  });

/** The first profile becomes the default until the owner selects another. */
export const selection =
  test("exports the owner's chosen default profile amongst several", (t) => {
    const owner = t.owner("Owner");
    const visitor = t.writer("Visitor");
    const first = Profile({});
    const second = Profile({});
    const home = Home({ owner, directory: [{ label: "Home" }] });
    return [
      owner.sends(first.rename, { displayName: "Ada" }),
      owner.sends(second.rename, { displayName: "Bea" }),
      owner.sees(home.profile, undefined),
      owner.presses(control("tab", "Profile", home)),
      owner.sends(home.addProfile, {
        root: "cf://localhost/first/~root",
        target: first,
      }),
      owner.sees(home.profile, first),
      owner.sends(home.addProfile, {
        root: "cf://localhost/second/~root",
        target: second,
      }),
      owner.sees(home.profile, first),
      owner.presses(button("Set default", home)),
      owner.sees(home.profile, second),
      owner.sends(second.rename, { displayName: "Bess" }),
      owner.sees(second.profile, { displayName: "Bess" }),
      owner.sees(home.profile, second),
      visitor.sees(home.profile, undefined),
    ];
  });

/** Only the creator's devices can see or advance a pending room run. */
export const roomCreation =
  test("T-SHARE-14 resumes one room run across Home sessions", (t) => {
    const owner = t.owner("Owner");
    const visitor = t.writer("Visitor");
    const home = Home({ owner });
    const second = owner.session("Other device");
    return [
      visitor.sends(home.startSpaceAct, {
        runId: "one",
        proposal: "signed genesis",
      }).refused("role"),
      owner.sees(home.pendingSpaceActs, []),
      owner.sends(home.startSpaceAct, {
        runId: "one",
        proposal: "signed genesis",
      }),
      owner.sends(home.startSpaceAct, {
        runId: "one",
        proposal: "signed genesis",
      }),
      second.sees(home.pendingSpaceActs, [{
        runId: "one",
        proposal: "signed genesis",
      }]),
      visitor.sends(home.acknowledgeSpaceAct, { runId: "one", step: "grant/A" })
        .refused("role"),
      second.sends(home.acknowledgeSpaceAct, { runId: "one", step: "grant/A" }),
      second.sends(home.acknowledgeSpaceAct, { runId: "one", step: "grant/A" }),
      owner.sees(home.spaceActReceipts, [{ runId: "one", step: "grant/A" }]),
      second.sends(home.acknowledgeSpaceAct, {
        runId: "one",
        step: "complete",
      }),
      owner.sees(home.pendingSpaceActs, []),
    ];
  });

/** Persona credentials stay private to the Home owner across sessions. */
export const personas =
  test("stores persona delegations privately for the owner alone", (t) => {
    const owner = t.owner("Ada");
    const second = owner.session("Laptop");
    const visitor = t.writer("Bea");
    const personaProfile = Profile({});
    const home = Home({ owner });
    return [
      owner.sends(personaProfile.rename, { displayName: "Work" }),
      visitor.sends(home.recordPersona, ({ read }) => ({
        principal: read(personaProfile.records)[0].principal,
        control: "ctrl",
        readsFor: "rf",
        profileAddress: "cf://localhost/work/~root",
        label: "Work",
      })).refused("role"),
      owner.sends(home.recordPersona, ({ read }) => ({
        principal: read(personaProfile.records)[0].principal,
        control: "",
        readsFor: "rf",
        profileAddress: "cf://localhost/work/~root",
        label: "Work",
      })).refused("handler"),
      owner.sends(home.recordPersona, ({ read }) => ({
        principal: read(personaProfile.records)[0].principal,
        control: "ctrl-1",
        readsFor: "rf-1",
        profileAddress: "cf://localhost/work/~root",
        label: " Work ",
      })),
      second.sees(home.personas, [{
        control: "ctrl-1",
        readsFor: "rf-1",
        profileAddress: "cf://localhost/work/~root",
        label: "Work",
      }]),
      owner.sends(home.updatePersonaReadsFor, ({ read }) => ({
        principal: read(personaProfile.records)[0].principal,
        readsFor: "rf-2",
      })),
      second.sees(home.personas, [{ readsFor: "rf-2" }]),
      visitor.sends(home.removePersona, ({ read }) => ({
        principal: read(personaProfile.records)[0].principal,
      })).refused("role"),
      owner.sends(home.removePersona, ({ read }) => ({
        principal: read(personaProfile.records)[0].principal,
      })),
      second.sees(home.personas, []),
    ];
  });
