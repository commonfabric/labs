import { assertEquals, assertRejects } from "@std/assert";

export type Workload = "lunch_poll" | "fabrichat" | "home" | "topics";
export type Actor = "ada" | "bea" | "reader";

export class RefusedWorkloadEvent extends Error {}

/** The adapter provides one fresh initialized native store per meaning test. */
export interface WorkloadSession {
  read(actor: Actor): Promise<Record<string, unknown>>;
  event(
    actor: Actor,
    event: string,
    args: Record<string, unknown>,
    eventId?: string,
  ): Promise<unknown>;
}

function assertRefused(
  run: () => Promise<unknown>,
  reason = "Event precondition failed",
) {
  return assertRejects(run, RefusedWorkloadEvent).then((error) => {
    assertEquals(error.message, reason);
  });
}

/** Checks the fixture's meaning through its public views and event surface. */
export async function checkLunchPoll(session: WorkloadSession) {
  const initial = await session.read("ada");
  const optionIds = [
    "noodles",
    "salad",
    "tacos",
    "pizza",
    "sushi",
    "dumplings",
    "soup",
    "curry",
    "sandwiches",
    "falafel",
  ];
  assertEquals(
    (initial.options as { $key: string }[]).map((row) => row.$key),
    optionIds,
  );
  assertEquals(
    (initial.ranking as { $key: string }[]).map((row) => row.$key),
    optionIds,
  );
  assertEquals(initial.ownVotes, []);
  assertEquals(initial.participants, []);
  await assertRefused(
    () => session.event("ada", "cast", { optionId: "noodles", color: "red" }),
  );
  await assertRefused(
    () => session.event("reader", "join", { name: "Reader" }),
    "Actor may not dispatch events",
  );
  await session.event("ada", "join", { name: "Ada" });
  await session.event("ada", "join", { name: "Ada" });
  await session.event("bea", "join", { name: "Bea" });
  await assertRefused(
    () => session.event("ada", "cast", { optionId: "ghost", color: "red" }),
  );
  await assertRefused(
    () =>
      session.event("ada", "cast", { optionId: "noodles", color: "purple" }),
  );
  await session.event("ada", "cast", { optionId: "noodles", color: "red" });
  await session.event("bea", "cast", { optionId: "noodles", color: "green" });
  await session.event("ada", "cast", { optionId: "salad", color: "green" });

  await session.event("bea", "cast", { optionId: "falafel", color: "yellow" });

  const ada = await session.read("ada");
  const bea = await session.read("bea");
  const reader = await session.read("reader");
  const initialTally = {
    red: [{ key: "noodles", count: 1 }],
    green: [{ key: "noodles", count: 1 }, { key: "salad", count: 1 }],
    yellow: [{ key: "falafel", count: 1 }],
  };
  assertEquals(ada.tallies, initialTally);
  assertEquals(bea.tallies, initialTally);
  assertEquals(reader.tallies, initialTally);
  assertEquals(reader.joined, false);
  assertEquals(reader.ownVotes, []);
  assertEquals(ada.joined, true);
  assertEquals(ada.ownVotes, [
    { optionId: "noodles", color: "red" },
    { optionId: "salad", color: "green" },
  ]);
  assertEquals(bea.ownVotes, [
    { optionId: "falafel", color: "yellow" },
    { optionId: "noodles", color: "green" },
  ]);
  assertEquals(reader.participants, [{ name: "Ada" }, { name: "Bea" }]);
  const ranking = ada.ranking as ({ $key: string } & Record<string, unknown>)[];
  assertEquals(ranking.map((row) => row.$key), [
    ...optionIds.slice(1),
    "noodles",
  ]);
  assertEquals(ranking[0], {
    $key: "salad",
    title: "Salad",
    ordinal: 1,
    red: 0,
    green: 1,
    yellow: 0,
  });

  await session.event("ada", "cast", { optionId: "noodles", color: "green" });
  assertEquals((await session.read("bea")).tallies, {
    red: [],
    green: [{ key: "noodles", count: 2 }, { key: "salad", count: 1 }],
    yellow: [{ key: "falafel", count: 1 }],
  });
  await session.event("ada", "cast", { optionId: "noodles", color: "green" });
  const afterToggle = await session.read("ada");
  assertEquals(afterToggle.ownVotes, [{ optionId: "salad", color: "green" }]);
  assertEquals(afterToggle.tallies, {
    red: [],
    green: [{ key: "noodles", count: 1 }, { key: "salad", count: 1 }],
    yellow: [{ key: "falafel", count: 1 }],
  });
  assertEquals((await session.read("bea")).ownVotes, bea.ownVotes);
}

export async function checkFabriChat(session: WorkloadSession) {
  const sentId = "688a50d5-6620-4a54-90e3-452dbeb48213";
  const root = JSON.stringify(["ada", sentId]);
  const reply = JSON.stringify(["bea", sentId]);
  assertEquals((await session.read("reader")).messages, []);
  await assertRefused(
    () => session.event("reader", "send", { text: "Hello" }),
    "Actor may not dispatch events",
  );
  await session.event("ada", "send", { id: "ignored", text: "Hello" }, sentId);
  await assertRefused(
    () => session.event("ada", "send", { text: "Replacement" }, sentId),
  );
  await assertRefused(
    () =>
      session.event(
        "bea",
        "reply",
        { text: "Welcome", rootId: "ghost" },
        sentId,
      ),
  );
  await session.event(
    "bea",
    "reply",
    { text: "Welcome", rootId: root },
    sentId,
  );
  await assertRefused(
    () => session.event("ada", "reply", { text: "Nested", rootId: reply }),
  );
  assertEquals((await session.read("reader")).messages, [
    { $key: root, issuer: "ada", text: "Hello", replyTo: "" },
    { $key: reply, issuer: "bea", text: "Welcome", replyTo: root },
  ]);
}

export async function checkHome(session: WorkloadSession) {
  const initial = await session.read("ada");
  assertEquals(initial.profile, null);
  assertEquals(initial.activeRoom, null);
  assertEquals(initial.privateRooms, []);
  assertEquals(initial.rooms, [{ $key: "general", title: "General" }]);
  await session.event("ada", "editProfile", { name: "Ada", bio: "Hello" });
  await session.event("bea", "editProfile", { name: "Bea", bio: "Welcome" });
  await assertRefused(
    () => session.event("reader", "editProfile", { name: "Reader", bio: "" }),
    "Actor may not dispatch events",
  );
  await assertRefused(
    () =>
      session.event("ada", "activateRoom", {
        roomId: "https://outside.example",
      }),
  );
  assertEquals((await session.read("ada")).activeRoom, null);
  await session.event("ada", "activateRoom", { roomId: "general" });
  const first = "7af64853-b36f-4032-a783-40f214a5aa02";
  const second = "caed6bae-d8ab-45d9-974c-aea02058b3c9";
  assertEquals((await session.read("ada")).activeRoom, "general");
  await session.event("ada", "addRoom", { title: "Design" }, first);
  await session.event("ada", "addRoom", { title: "Engineering" }, second);
  await assertRefused(
    () => session.event("bea", "activateRoom", { roomId: first }),
  );
  await session.event("ada", "activateRoom", { roomId: second });
  await session.event("ada", "addFavorite", { roomId: first });
  await assertRefused(
    () => session.event("bea", "addFavorite", { roomId: first }),
  );
  assertEquals(await session.read("ada"), {
    profile: { name: "Ada", bio: "Hello" },
    rooms: initial.rooms,
    privateRooms: [{ $key: first, title: "Design" }, {
      $key: second,
      title: "Engineering",
    }],
    activeRoom: second,
    favorites: [{ $key: first, shared: false, title: "Design" }],
    namedProfiles: [],
    selectedProfile: null,
  });
  assertEquals(await session.read("bea"), {
    profile: { name: "Bea", bio: "Welcome" },
    rooms: initial.rooms,
    privateRooms: [],
    activeRoom: null,
    favorites: [],
    namedProfiles: [],
    selectedProfile: null,
  });
  assertEquals((await session.read("reader")).profile, null);
  assertEquals((await session.read("reader")).privateRooms, []);
  await session.event("bea", "addRoom", { title: "Different" }, first);
  assertEquals((await session.read("bea")).privateRooms, [{
    $key: first,
    title: "Different",
  }]);
  assertEquals((await session.read("ada")).privateRooms, [
    { $key: first, title: "Design" },
    { $key: second, title: "Engineering" },
  ]);
}

export async function checkTopics(session: WorkloadSession) {
  assertEquals((await session.read("reader")).topics, []);
  await assertRefused(
    () => session.event("reader", "file", { title: "Denied", body: "" }),
    "Actor may not dispatch events",
  );
  await assertRefused(
    () => session.event("ada", "file", { title: "  ", body: "Rejected" }),
  );
  await session.event("ada", "file", {
    title: "  Opening  ",
    body: "  Original  ",
  });
  await session.event("bea", "file", { title: "Another", body: "" });
  const board = await session.read("reader");
  assertEquals(board.topics, [
    { $key: "[2]", number: 2, title: "Another", body: "" },
    {
      $key: "[1]",
      number: 1,
      title: "Opening",
      body: "  Original  ",
    },
  ]);
  assertEquals(board.references, []);
  await assertRefused(
    () =>
      session.event("bea", "addReference", {
        sourceId: "[1]",
        targetId: "[2]",
      }),
  );
  await assertRefused(
    () =>
      session.event("ada", "addReference", {
        sourceId: "[1]",
        targetId: "ghost",
      }),
  );
  await assertRefused(
    () =>
      session.event("ada", "addReference", {
        sourceId: "[1]",
        targetId: "[1]",
      }),
  );
  await session.event("ada", "addReference", {
    sourceId: "[1]",
    targetId: "[2]",
  });
  await session.event("ada", "addReference", {
    sourceId: "[1]",
    targetId: "[2]",
  });
  assertEquals((await session.read("reader")).references, [
    { sourceId: "[1]", targetId: "[2]" },
  ]);

  for (let number = 3; number <= 51; ++number) {
    await session.event("bea", "file", { title: `Topic ${number}`, body: "" });
  }
  const latest = (await session.read("reader")).topics;
  assertEquals(latest, [
    ...Array.from({ length: 49 }, (_, index) => {
      const number = 51 - index;
      return {
        $key: `[${number}]`,
        number,
        title: `Topic ${number}`,
        body: "",
      };
    }),
    { $key: "[2]", number: 2, title: "Another", body: "" },
  ]);
}
