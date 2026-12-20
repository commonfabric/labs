/** Seeds the conversation and its linked attachment providers. */

const actor = { principal: true };
const room = "studio";

/** Initial collection entries in installation order. */
export const rows: {
  relation: string;
  id: string;
  fields: Record<string, unknown>;
}[] = [
  {
    relation: "rooms",
    id: "studio",
    fields: {
      key: room,
      owner: actor,
      place: { tag: 0, payload: { 0: "group", 1: "Design studio" } },
    },
  },
  {
    relation: "rooms",
    id: "dm",
    fields: {
      key: "dm",
      owner: actor,
      place: { tag: 1, payload: { 0: "direct", 1: "Amara" } },
    },
  },
  {
    relation: "rooms",
    id: "garden",
    fields: {
      key: "garden",
      owner: actor,
      place: { tag: 2, payload: { 0: "Greenhouse", 1: "shared" } },
    },
  },
  { relation: "members", id: "anna", fields: { room, name: "Anna", actor } },
];

/** Attachment kinds, titles and preview text in display order. */
export const cards = [
  ["file", "Plan.pdf", "PDF · 248 KB"],
  ["invite", "Garden club", "Greenhouse"],
  ["link", "Reference", "https://example.org/"],
  ["note", "Field notes", "Meet at the north gate."],
  ["poll", "Best day?", "Saturday or Sunday"],
];

/** Provider exports keyed by attachment kind. */
export const implementations = new Map([["note", "Note"], ["poll", "Poll"], [
  "link",
  "LinkCard",
]]);

for (const [kind, title, value] of cards) {
  rows.push({
    relation: "cards",
    id: kind,
    fields: {
      room,
      title,
      kind,
      value,
      pinChanges: 0,
      item: implementations.has(kind) ? { ref: kind } : undefined,
    },
  });
}

/** Quoted message outside the initial window. */
export const first = "Remember to bring the samples.";

for (let i = 0; i < 32; i++) {
  const text = i === 0
    ? first
    : i === 25
    ? "**Review sketches**"
    : i === 30
    ? "When can we meet?"
    : i === 31
    ? "Sunday at noon."
    : "Sketch " + i;
  rows.push({
    relation: "bodies",
    id: "body" + i,
    fields: { text, name: "Anna", author: actor },
  });
  rows.push({
    relation: "messages",
    id: "m" + i,
    fields: {
      room,
      body: { ref: "body" + i },
      stamp: "10:" + String(i).padStart(2, "0"),
      sent: i,
      replies: i === 30 ? 1 : 0,
      edited: false,

      status: "live",
      card: i >= 26 && i <= 30 ? { ref: cards[i - 26][0] } : undefined,
      root: i === 31 ? { ref: "m30" } : undefined,
      quote: i === 30 ? { ref: "m0" } : undefined,
    },
  });
}
