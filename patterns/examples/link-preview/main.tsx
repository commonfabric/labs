/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

/** Address shared by the editor and its link. */
type Input = {
  /** Destination of the link before anybody edits it. */
  url: Default<string, "https://github.com">;
};

const edit = handler<{ detail: { value: string } }, Input>((event, s) => {
  s.url = event.detail.value;
});

/** Keeps incomplete addresses out of the link while the user types. */
function hasAddress(url: string) {
  const host = /^https:\/\/([a-z0-9-]+\.)+[a-z0-9-]+(:[0-9]+)?([/?#]\S*)?$/i
    .test(url);
  const ipv6 = /^https:\/\/\[[0-9a-f:.]+\](:[0-9]+)?([/?#]\S*)?$/i.test(url);
  return host || ipv6;
}

/** Shows a link and keeps the title in sync with the entered URL. */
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
        ? <a href={s.url}>{s.url}</a>
        : <p role="status">Enter an HTTPS URL to open the page.</p>}
    </cf-vstack>
  ),
}));

export default LinkPreview;
