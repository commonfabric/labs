/**
 * An invitation link the page was opened on: `/join?host&space&invite#code`,
 * as `buildInviteLink()` makes one on the shell's origin, which the shell
 * offers its user to join with. The worker reads and redeems it; the page
 * only takes it out of the address before anything else can see it.
 */

/**
 * Returns the invitation link the page was opened on, secret included, and
 * takes it out of the address, or returns `undefined` for a page opened on
 * anything else. A link the page was opened on inside a frame is taken out of
 * the address and returned as `undefined`: the frame's parent chose the
 * address, and the confirmation the shell asks for joining is one a person
 * cannot see is the shell's there.
 *
 * Call it before anything is awaited, as the device-link and pairing readers
 * are, so that the code in the fragment survives into no session history,
 * bookmark or synced tab. As for those, the browser's own history and the
 * navigation timing entry still hold the address as it was opened.
 */
export function consumeJoinLink(): string | undefined {
  const location = globalThis.location;
  if (!location) return undefined;
  const opened = new URL(location.href);
  if (opened.pathname !== "/join" || !opened.searchParams.has("invite")) {
    return undefined;
  }
  try {
    globalThis.history?.replaceState(null, "", new URL("/", opened).href);
  } catch {
    // A history that refuses the change leaves the code in the address; the
    // join is still the person's to confirm.
  }
  const top = globalThis.top;
  if (top && top !== globalThis.self) return undefined;
  return opened.href;
}
