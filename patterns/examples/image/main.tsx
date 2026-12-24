/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** Displays a shared image with an optional caption. */

import {
  type BlobRef,
  type Default,
  handler,
  myRole,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

/** Source and description of the image. */
interface ImageInput {
  /** Stored file shown by the image element. */
  file?: BlobRef;

  /** Outside address of the image, shown as a link. */
  url: Default<string, "">;

  /** Optional text beneath the image. */
  caption: Default<string, "">;
}

const choose = handler<
  { files: { file: BlobRef; name: string }[] },
  ImageInput
>(({ files }, state) => {
  const picked = files.find(({ file }) => file.type.startsWith("image/"));
  if (picked === undefined) {
    throw new Error("Choose an image file.");
  }
  state.file = picked.file;
});

/** Uses the caption for the piece name and alternative text when present. */
export const Image = pattern((s: PatternState<ImageInput>) => {
  const alt = s.caption === "" ? "Image" : s.caption;
  const hasCaption = s.caption !== "";
  return {
    name: alt,
    file: s.file,
    url: s.url,
    choose: choose(s),
    caption: s.caption,
    alt,
    hasCaption,
    [UI]: (
      <section style="display:grid;gap:0.5rem;justify-items:center">
        {s.file !== undefined && (
          <img
            src={s.file}
            alt={alt}
            style="max-width:100%;width:100%;height:auto;border-radius:8px;object-fit:contain"
          />
        )}
        {s.file === undefined && s.url !== "" && <a href={s.url}>{alt}</a>}
        {myRole() === "owner" || myRole() === "writer"
          ? <cf-file oncf-files={choose(s)} />
          : <></>}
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
