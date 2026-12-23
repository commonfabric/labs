/**
 * Dark color theme for terminal UIs: a modern dark scheme. Light-gray text on
 * a near-black editor surface, with a One-Dark-inspired accent palette and a
 * slightly lighter surface for bars and dialogs.
 */

import { hex, type Style } from "./ansi.ts";
import type { TokenClass } from "./model.ts";

const C = {
  // Surfaces, darkest to lightest.
  editorBg: hex("#14161b"), // the main content background
  selectionBg: hex("#2b313d"), // the selected item's background
  panel: hex("#24272f"), // status bar and dialog panels (elevated)
  panelHi: hex("#343a45"), // the highlighted line inside a panel
  shadow: hex("#0a0b0e"), // the drop shadow, darker than any surface
  // Text.
  fg: hex("#abb2bf"), // default text
  fgBright: hex("#e6e6e6"), // titles, emphasis
  fgDim: hex("#5c6370"), // punctuation and muted labels
  ink: hex("#1b1e24"), // dark text drawn on a bright accent (buttons)
  // Accents.
  red: hex("#e06c75"),
  green: hex("#98c379"),
  yellow: hex("#e5c07b"),
  orange: hex("#d19a66"),
  blue: hex("#61afef"),
  purple: hex("#c678dd"),
  cyan: hex("#56b6c2"),
  white: hex("#ffffff"),
  // Full-row tints for what was added and what was taken out.
  addBg: hex("#172a18"),
  delBg: hex("#331c22"),
  // The green button face.
  button: hex("#4b9e5f"),
} as const;

/** The dark theme palette shared by CLI terminal UIs. */
export const palette = C;

const TOKEN_STYLES: Record<TokenClass, Style> = {
  plain: { fg: C.fg },
  punctuation: { fg: C.fgDim },
  string: { fg: C.green },
  markdownQuote: { fg: C.fgDim },
  sectionHeader: { fg: C.fgBright, bold: true, underline: true },
  callName: { fg: C.blue },
};

/** The style rendered Markdown draws a token of class `cls` in. */
export function styleFor(cls: TokenClass): Style {
  return TOKEN_STYLES[cls];
}

/** Chrome styles for interactive UI elements. */
export const ui: { readonly buttonKey: Style } = {
  /** The highlighted shortcut letter on a button face. */
  buttonKey: { fg: C.yellow, bg: C.button, bold: true },
};
