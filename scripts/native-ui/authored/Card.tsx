// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language
import {
  type InstanceRef,
  pattern,
  type PatternState,
} from "@commonfabric/pattern-language";

import { constellation } from "./Constellation.tsx";

// The public contract names the nested slots that describe returns by position.
interface Summary {
  author: string;
  count: number;
  number: number;
  title: string;
}
interface Provider {
  activity: Summary[];
  revision: number;
}
interface View {
  stars: Summary[];
  selected: number;
}

export default pattern(
  ({ page }: PatternState<{ page: InstanceRef<Provider> }>) => {
    const stars = page.activity.slice(0, 7);
    const selected = cursor(stars[0].number);
    const view: View = { stars, selected };
    return {
      ...page,
      webPanel: (
        <web-page
          style="digest"
          text="Topics · Night sky"
          value={page.revision}
        >
          <web-group style="postcard">
            <web-group style="mast">
              <web-text style="issue" text="TOPICS   /   FIELD NOTES" />
              <web-link key="split" text="Open discussions ↗" />
            </web-group>
            <web-heading style="cover" text="In conversation" />
            {constellation(view)}
            <web-group style="caption">
              <web-status text={"Selected   /   #" + String(view.selected)} />
              <web-link key="scene" text="Expand sky ↗" />
            </web-group>
          </web-group>
        </web-page>
      ),
    };
  },
);
