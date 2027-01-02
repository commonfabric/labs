/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** The stickers and the hearts of a new wish. The page keeps what is chosen. */

import {
  pattern,
  type PatternState,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";

import { choice, quiet, row, stack } from "./styles.ts";
import { heartWords, stickerName } from "./wishes.ts";

interface PickerInput {
  sticker: string;
  hearts: number;
  chooseSticker: Verb<{ sticker: string }>;
  chooseHearts: Verb<{ hearts: number }>;
}

export const Picker = pattern((p: PatternState<PickerInput>) => ({
  [UI]: (
    <div style={stack}>
      <div role="group" aria-label="Sticker" style={row}>
        {["🎁", "🧸", "📚", "🎨", "⚽", "🚲", "🎮", "👕", "🎟️"].map(
          (sticker) => (
            <button
              type="button"
              title={stickerName(sticker)}
              aria-label={stickerName(sticker)}
              aria-pressed={p.sticker === sticker ? "true" : "false"}
              style={choice(p.sticker === sticker)}
              onClick={() => p.chooseSticker({ sticker })}
            >
              {sticker}
            </button>
          ),
        )}
      </div>
      <div role="group" aria-label="How much" style={row}>
        {[1, 2, 3].map((hearts) => (
          <button
            type="button"
            aria-label={heartWords(hearts)}
            aria-pressed={p.hearts === hearts ? "true" : "false"}
            style={choice(p.hearts === hearts)}
            onClick={() => p.chooseHearts({ hearts })}
          >
            {"💗".repeat(hearts)}
          </button>
        ))}
        <span role="status" style={quiet}>{heartWords(p.hearts)}</span>
      </div>
    </div>
  ),
}));
