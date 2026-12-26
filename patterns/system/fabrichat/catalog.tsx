/** Manages live pieces available to the members of one room. */

import {
  handler,
  type InstanceRef,
  type PatternState,
} from "@commonfabric/pattern-language";

import { type Attachment, Note } from "./pieces.tsx";
import type { Card, Chat, Message } from "./rows.tsx";

/** Adds a live reference to the current room without changing its access. */
export const share = handler<
  { item: InstanceRef<Attachment> },
  Pick<Chat, "current" | "cards">
>(({ item }, s) => {
  if (s.cards.some((card) => card.room === s.current && card.item === item)) {
    throw new Error("This piece is already shared.");
  }
  // Each viewer reads the title under the provider’s access rules.
  s.cards.push({
    item,
    room: s.current,
    title: "Shared piece",
    kind: "reference",
    value: "",
    pinChanges: 0,
  });
});

/** Creates a note that members can use even without a Home library. */
export const createNote = handler<
  { detail: { value: string } },
  Pick<Chat, "current" | "cards">
>(({ detail }, s) => {
  const title = detail.value.trim();
  if (title === "") throw new Error("Name the note first.");
  const item: InstanceRef<Attachment> = Note({ title });
  s.cards.push({
    item,
    room: s.current,
    title,
    kind: "piece",
    value: "",
    pinChanges: 0,
  });
});

/** Withdraws the card from the room and its messages. */
export const unshare = handler<
  { card: Card },
  Pick<Chat, "current" | "cards" | "picked">
>(({ card }, s) => {
  requireCard(s, card);
  if (s.picked === card) s.picked = undefined;
  // Other members' drafts and posted messages can still refer to this row.
  card.item = undefined;
  card.title = "Piece removed";
  card.kind = "removed";
  card.value = "";
  card.pinChanges = 0;
});

/** Calls the provider on a live message in this room. */
export function pressPiece(
  s: PatternState<Pick<Chat, "messages" | "current">>,
  message: Message,
) {
  const card = message.card;
  if (
    !s.messages.includes(message) || message.room !== s.current ||
    message.status !== "live" || card === undefined || card.room !== s.current
  ) {
    throw new Error("Attachment unavailable.");
  }
  const item = card.item;
  if (item === undefined) throw new Error("No attachment provider.");
  item.toggle();
}

/** Only current, shared cards can be picked or withdrawn. */
export function requireCard(
  s: PatternState<Pick<Chat, "cards" | "current">>,
  card: Card,
) {
  if (
    !s.cards.includes(card) || card.room !== s.current ||
    card.kind === "removed"
  ) {
    throw new Error("Attachment unavailable.");
  }
}
