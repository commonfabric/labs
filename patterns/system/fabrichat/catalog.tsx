/** Manages live pieces available to the members of one room. */

import {
  type BlobRef,
  handler,
  type InstanceRef,
  isUnavailable,
  type PatternState,
} from "@commonfabric/pattern-language";

import { Note } from "./note.tsx";
import type { Attachment, RoomNote } from "./pieces.tsx";
import type { Card, Chat, Message, PendingFile } from "./rows.tsx";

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
  const note: InstanceRef<RoomNote> = Note({ title });
  s.cards.push({
    note,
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
  card.note = undefined;
  card.title = "Piece removed";
  card.kind = "removed";
  card.value = "";
  card.pinChanges = 0;
});

/** Calls the provider on a live message in this room. */
export const togglePiece = handler<
  { message: Message },
  Pick<Chat, "messages" | "current">
>(({ message }, s) => {
  const card = message.card;
  if (
    !s.messages.includes(message) || message.room !== s.current ||
    message.status !== "live" || card === undefined || card.room !== s.current
  ) {
    throw new Error("Attachment unavailable.");
  }
  const item = card.note;
  if (item === undefined) throw new Error("No attachment provider.");
  item.toggle();
});

/** Records only changes committed by the room's note provider. */
export const recordPins = handler<{ card: Card }, Pick<Chat, "cards">>(
  ({ card }, s) => {
    if (!s.cards.includes(card) || card.kind !== "piece") return;
    const count = card.note?.pinChanges;
    if (
      !isUnavailable(count) && count !== undefined && count > card.pinChanges
    ) {
      card.pinChanges = count;
    }
  },
);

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

/** Adds a single file to the draft. */
export const attach = handler<
  { files: { file: BlobRef; name: string }[] },
  Pick<Chat, "uploads">
>(({ files }, s) => {
  if (files.length + s.uploads.length > 1) {
    throw new Error("Choose one file per message.");
  }
  for (const entry of files) {
    s.uploads.push({ name: entry.name, file: entry.file });
  }
});

/** Removes the file from the draft. */
export const drop = handler<{ entry: PendingFile }, Pick<Chat, "uploads">>(
  ({ entry }, s) => {
    if (s.uploads.includes(entry)) s.uploads.remove(entry);
  },
);
