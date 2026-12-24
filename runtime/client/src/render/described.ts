/** Tells a screen reader what a reviewed control confirms. */

let notes = 0;

/** Whether the name of the control contains what is drawn inside it. */
function isNamedByContent(element: Element, values: readonly string[]) {
  const hidden = element.querySelector("[aria-hidden=true]");
  if (hidden || element.hasAttribute("aria-labelledby")) return false;
  const label = element.getAttribute("aria-label");
  return label === null || values.every((value) => label.includes(value));
}

/**
 * Returns a function that brings the description of a control up to date with
 * the values that it discloses. A label of the pattern replaces the content of
 * a control for a person who listens to the page, so the description repeats
 * what the label leaves out.
 */
export function describeControl(
  element: Element,
  read: () => readonly string[],
) {
  let note: HTMLElement | undefined;
  return () => {
    const values = read();
    const others = (element.getAttribute("aria-describedby") ?? "")
      .split(/\s+/).filter((id) => id && id !== note?.id);
    if (!values.length || isNamedByContent(element, values)) {
      if (!note) return;
      note.remove();
      note = undefined;
      if (others.length) {
        element.setAttribute("aria-describedby", others.join(" "));
      } else element.removeAttribute("aria-describedby");
      return;
    }
    if (!note) {
      note = document.createElement("span");
      note.id = `cf-confirms-${++notes}`;
      note.hidden = true;
      element.append(note);
    }
    note.textContent = [element.getAttribute("aria-description"), ...values]
      .filter(Boolean).join(", ");
    element.setAttribute("aria-describedby", [...others, note.id].join(" "));
  };
}
