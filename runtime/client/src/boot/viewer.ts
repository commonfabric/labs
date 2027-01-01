/** Development identity selection for registered row controls. */

import { provideSoundPreference } from "../../../ui/src/v2/components/cf-tones/preference.ts";
import type { ViewSubscription } from "../host/mod.ts";

/** Changing the viewer establishes a fresh authenticated session. */
export function selectViewer(
  root: HTMLElement,
  viewers: readonly string[],
  viewer: number,
  sub: Pick<ViewSubscription, "space" | "instance">,
) {
  provideSoundPreference(
    root,
    viewers[viewer],
    sub.space,
    sub.instance ?? "root",
  );
  const picker = document.createElement("select");
  picker.setAttribute("aria-label", "Development identity");
  for (const name of viewers) picker.add(new Option(name, name));
  picker.selectedIndex = viewer;
  picker.onchange = () => {
    const url = new URL(location.href);
    url.searchParams.set("viewer", String(picker.selectedIndex));
    location.assign(url);
  };
  root.before(picker);
}
