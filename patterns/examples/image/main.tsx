/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** Displays a shared image with an optional caption. */

import {
  type Default,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

/** Source and description of the image. */
interface ImageInput {
  /** Address loaded by the image element. */
  url: Default<string, "">;

  /** Optional text beneath the image. */
  caption: Default<string, "">;
}

/** Uses the caption for the piece name and alternative text when present. */
export const Image = pattern((s: PatternState<ImageInput>) => {
  const alt = s.caption === "" ? "Image" : s.caption;
  const hasCaption = s.caption !== "";
  return {
    name: alt,
    url: s.url,
    caption: s.caption,
    alt,
    hasCaption,
    [UI]: (
      <section style="display:grid;gap:0.5rem;justify-items:center">
        <img
          src={s.url}
          alt={alt}
          style="max-width:100%;width:100%;height:auto;border-radius:8px;object-fit:contain"
        />
        {hasCaption
          ? (
            <div style="font-size:14px;text-align:center;padding:4px 0;color:var(--cf-theme-color-text-muted)">
              {s.caption}
            </div>
          )
          : <></>}
      </section>
    ),
  };
});

export default Image;
