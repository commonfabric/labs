/** Owner controls for the reference that Home offers to a room. */

import {
  handler,
  type InstanceRef,
  type RequiresOwner,
} from "@commonfabric/pattern-language";
import type { Resources } from "./cards.tsx";
import { type HomeInput, requireOwner, type SavedPiece } from "./model.ts";

/** Registers a live piece for the owner's pickers. */
export const savePiece = handler<
  RequiresOwner<SavedPiece>,
  Pick<HomeInput, "owner" | "savedPieces">
>(({ item }, state, { issuer }) => {
  requireOwner(state.owner, issuer);
  if (!state.savedPieces.some((piece) => piece.item === item)) {
    state.savedPieces.push({ item });
  }
});

/** Chooses which saved reference to offer in the owner's rooms. */
export const selectPiece = handler<
  RequiresOwner<{ piece: SavedPiece }>,
  Pick<HomeInput, "owner" | "savedPieces" | "selectedPiece">
>(({ piece }, state, { issuer }) => {
  requireOwner(state.owner, issuer);
  if (!state.savedPieces.includes(piece)) {
    throw new Error("Choose a saved piece.");
  }
  state.selectedPiece = piece;
});

/** Removes a reference without changing the piece or any room using it. */
export const forgetPiece = handler<
  RequiresOwner<{ piece: SavedPiece }>,
  Pick<HomeInput, "owner" | "savedPieces" | "selectedPiece">
>(({ piece }, state, { issuer }) => {
  requireOwner(state.owner, issuer);
  if (!state.savedPieces.includes(piece)) {
    throw new Error("Choose a saved piece.");
  }
  if (state.selectedPiece === piece) state.selectedPiece = undefined;
  state.savedPieces.remove(piece);
});

/** Registers the owner's resource provider, or clears it when omitted. */
export const setResources = handler<
  RequiresOwner<{ provider?: InstanceRef<Resources> }>,
  Pick<HomeInput, "owner" | "resources">
>(({ provider }, state, { issuer }) => {
  requireOwner(state.owner, issuer);
  state.resources = provider;
});
