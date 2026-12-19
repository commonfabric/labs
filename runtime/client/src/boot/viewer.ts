/** Development identity selection for registered row controls. */

/** Changing the viewer establishes a fresh authenticated session. */
export function selectViewer(
  root: Element,
  viewers: readonly string[],
  viewer: number,
) {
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
