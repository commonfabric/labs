/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

/** Address shared by the editor and its preview. */
type Input = {
  /** Destination shown on first opening the preview. */
  url: Default<string, "https://github.com">;
};

const edit = handler<{ detail: { value: string } }, Input>((event, s) => {
  s.url = event.detail.value;
});

/** Keeps incomplete addresses out of the preview while the user types. */
function hasAddress(url: string) {
  const host = /^https:\/\/([a-z0-9-]+\.)+[a-z0-9-]+(:[0-9]+)?([/?#]\S*)?$/i
    .test(url);
  const ipv6 = /^https:\/\/\[[0-9a-f:.]+\](:[0-9]+)?([/?#]\S*)?$/i.test(url);
  return host || ipv6;
}

/** Shows a link preview and keeps the title in sync with the entered URL. */
export const LinkPreview = pattern((s: PatternState<Input>) => ({
  name: `Link Preview: ${s.url}`,
  url: s.url,
  [UI]: (
    <cf-vstack style={{ gap: "12px" }}>
      <cf-input
        aria-label="URL"
        value={s.url}
        placeholder="Enter a URL..."
        oncf-input={edit(s)}
      />
      {hasAddress(s.url)
        ? <cf-link-preview url={s.url} />
        : <p role="status">Enter a public HTTPS URL to preview the page.</p>}
    </cf-vstack>
  ),
}));

export default LinkPreview;
