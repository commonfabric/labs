/**
 * Initial status and managed-space labels from the private Home.
 * @jsxImportSource @commonfabric/pattern-language
 * @jsxImportSourceTypes @commonfabric/pattern-language
 */

// Exercise the same public import an external pattern uses.
// deno-lint-ignore cf-package/no-self-import
import {
  type Default,
  type JSX,
  pattern,
  type PerSpace,
  UI,
} from "@commonfabric/pattern-language";

interface ManagedSpaceLabel {
  name: string;
}

interface HomeInput {
  spaces: PerSpace<Default<ManagedSpaceLabel[], []>>;
  defaultAppUrl: PerSpace<Default<string, "">>;
}

interface HomeSummary {
  [UI]: JSX.Element;
  spaceNames: string[];
  hasSpaces: boolean;
  defaultAppUrl: string;
}

export default pattern<HomeInput, HomeSummary>(({ spaces, defaultAppUrl }) => ({
  [UI]: (
    <section>
      <h2>My spaces</h2>
      {spaces.length === 0
        ? <p>No spaces yet.</p>
        : <ul>{spaces.map((space) => <li>{space.name}</li>)}</ul>}
    </section>
  ),
  spaceNames: spaces.map((space) => space.name),
  hasSpaces: spaces.length > 0,
  defaultAppUrl,
}));
