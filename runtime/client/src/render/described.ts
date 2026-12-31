/** Tells a screen reader what a reviewed control confirms. */

/** A value that a control discloses, with the nodes in it that show it. */
interface Value {
  readonly text: string;
  readonly nodes: readonly Node[];
}

/** Whether a person who listens to the page hears the content of the node. */
function isSpoken(node: Node) {
  const element = node instanceof Element ? node : node.parentElement;
  return !element?.closest("[aria-hidden=true]");
}

/** Whether the name of the control contains the values drawn inside it. */
function isNamedByContent(element: Element, values: readonly Value[]) {
  if (element.hasAttribute("aria-labelledby")) return false;
  const label = element.getAttribute("aria-label");
  return values.every(({ text, nodes }) =>
    label === null ? nodes.some(isSpoken) : label.includes(text)
  );
}

/**
 * Returns a function that brings the description of a control up to date with
 * the values that it discloses. A label of the pattern replaces the content of
 * a control for a person who listens to the page, so the description repeats
 * what the label leaves out.
 */
export function describeControl(
  element: Element,
  read: () => readonly Value[],
) {
  let note: HTMLElement | undefined;
  const added = new Set<string>();
  const generated = new Map<Element, string>();
  return () => {
    const all = read();
    const previous = element.getAttribute("aria-describedby");
    const others = (previous ?? "")
      .split(/\s+/).filter((id) => id && id !== note?.id && !added.has(id));
    added.clear();
    // Refer to the display itself so a host lookup or rename updates what
    // a person hears. Each act has several holes, but only one description.
    const values = all.filter(({ nodes }) => {
      const act = nodes.find((node): node is Element =>
        node instanceof Element && node.localName === "cf-access"
      );
      if (!act) return true;
      if (
        element.hasAttribute("aria-labelledby") ||
        element.hasAttribute("aria-label") || !isSpoken(act)
      ) {
        if (!act.id) {
          act.id = `cf-act-${crypto.randomUUID()}`;
          generated.set(act, act.id);
        }
        if (!others.includes(act.id)) {
          added.add(act.id);
          others.push(act.id);
        }
      }
      return false;
    });
    for (const [act, id] of generated) {
      if (act.id === id && added.has(id)) continue;
      if (act.id === id) act.removeAttribute("id");
      generated.delete(act);
    }
    if (!values.length || isNamedByContent(element, values)) {
      note?.remove();
      note = undefined;
      if (!others.length) element.removeAttribute("aria-describedby");
      else if (previous !== others.join(" ")) {
        element.setAttribute("aria-describedby", others.join(" "));
      }
      return;
    }
    if (!note) {
      note = document.createElement("span");
      // A pattern can choose the identifiers of its own elements.
      note.id = `cf-confirms-${crypto.randomUUID()}`;
      note.hidden = true;
      element.append(note);
    }
    note.textContent = [
      element.getAttribute("aria-description"),
      ...values.map(({ text }) => text),
    ].filter(Boolean).join(", ");
    element.setAttribute("aria-describedby", [...others, note.id].join(" "));
  };
}
