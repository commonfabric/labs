/** Checks Home's owner-only directory and membership views. */

import {
  button,
  control,
  field,
  test,
} from "@commonfabric/pattern-language/test";

import { Home } from "./main.tsx";

export const agentRequests =
  test("shows the owner one active notice until completion", (t) => {
    const owner = t.owner("Owner");
    const visitor = t.writer("Visitor");
    const home = Home({ owner });
    return [
      visitor.sends(home.announceAgent, {
        queue: "queue",
        space: "origin",
        requestId: "job",
        status: "pending",
      }).refused("policy"),
      owner.sends(home.announceAgent, {
        queue: "queue",
        space: "origin",
        requestId: "job",
        status: "pending",
      }),
      owner.presses(control("tab", "Agent runs", home)),
      owner.sees(home.agentNotices, [{
        queue: "queue",
        space: "origin",
        requestId: "job",
      }]),
      visitor.lacks(control("tab", "Agent runs", home)),
      owner.sends(home.announceAgent, {
        queue: "queue",
        space: "origin",
        requestId: "job",
        status: "claimed",
      }),
      owner.sees(home.agentNotices, [{ requestId: "job" }]),
      owner.sends(home.announceAgent, {
        queue: "queue",
        space: "origin",
        requestId: "job",
        status: "completed",
      }),
      owner.sees(home.agentNotices, []),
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

/** An existing profile belongs to the same owner in both sessions. */
export const profile =
  test("shares profile changes across private Home tabs", (t) => {
    const owner = t.owner("Owner");
    const second = owner.session("Other tab");
    const visitor = t.writer("Visitor");
    const home = Home({
      owner,
      directory: [{ label: "Home" }],
      profiles: [{ name: "Ada", lastUsed: 0, retired: false }],
    });
    return [
      owner.presses(control("tab", "Agent runs", home)),
      owner.presses(control("tab", "Chats", home)),
      owner.lacks(button("Retire", home)),
      owner.presses(control("tab", "Profile", home)),
      visitor.lacks(button("Retire", home)),
      owner.sees(home.profile, { name: "Ada" }),
      owner.presses(button("Retire", home)),
      owner.sees(home.profile, undefined),
      second.lacks(button("Restore", home)),
      second.presses(control("tab", "Profile", home)),
      second.presses(button("Restore", home)),
      owner.presses(button("Set default", home)),
      second.lacks(button("Retire", home)),
      second.lacks(button("Set default", home)),
      second.sees(home.profile, { name: "Ada" }),
      visitor.sees(home.profile, undefined),
    ];
  });

/** The first profile becomes the default until the owner selects another. */
export const selection =
  test("exports only the owner's active profile", (t) => {
    const owner = t.owner("Owner");
    const visitor = t.writer("Visitor");
    const home = Home({ owner, directory: [{ label: "Home" }] });
    return [
      owner.sees(home.profile, undefined),
      owner.presses(control("tab", "Profile", home)),
      owner.fills(field("Profile name", home), "Ada"),
      owner.presses(button("Create profile", home)),
      owner.sees(home.profile, { name: "Ada" }),
      owner.lacks(button("Rename Ada", home)),
      owner.fills(field("Profile name", home), "Bea"),
      owner.presses(button("Create profile", home)),
      owner.lacks(button("Rename Bea", home)),
      owner.sees(home.profile, { name: "Ada" }),
      owner.presses(button("Set default", home)),
      owner.sees(home.profile, { name: "Bea" }),
      owner.fills(field("Profile name", home), "Bess"),
      owner.presses(button("Rename Bea", home)),
      owner.sees(home.profile, { name: "Bess" }),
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
      }).refused("policy"),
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
        .refused("policy"),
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

/** The public name is independent of private profiles and requires the owner. */
export const chatProfile =
  test("shares only the name explicitly entered for FabriChat", (t) => {
    const owner = t.owner("Ada");
    const second = owner.session("Laptop");
    const visitor = t.writer("Bea");
    const home = Home({ owner });
    return [
      owner.presses(control("tab", "Profile", home)),
      owner.fills(field("Profile name", home), "Private"),
      owner.presses(button("Create profile", home)),
      owner.sees(home.chatProfile, undefined),
      visitor.sends(home.publishChatProfile, { name: "Ada" }).refused("policy"),
      owner.sends(home.publishChatProfile, { name: " " }).refused("handler"),
      owner.fills(field("Chat display name", home), " Ada "),
      owner.presses(button("Share name in chats", home)),
      second.sees(home.chatProfile, { name: "Ada" }),
      visitor.sees(home.chatProfile, undefined),
      visitor.sends(home.withdrawChatProfile, undefined).refused("policy"),
      owner.sends(home.publishChatProfile, { name: "Ada L." }),
      second.sees(home.chatProfile, { name: "Ada L." }),
      owner.presses(button("Stop sharing in new messages", home)),
      second.sees(home.chatProfile, undefined),
      owner.sees(home.profile, { name: "Private" }),
    ];
  });
