/** Opens a space using the engine build selected by the Web Weaver host. */

const status = document.querySelector('[role="status"]');
const pattern = document.getElementById("pattern");
const signOut = document.getElementById("sign-out");
const { base, identity, main, wasm, worker } =
  document.querySelector("script[data-main]").dataset;

/** Displays a host error separately from the mounted pattern. */
function report(message) {
  status.textContent = message;
  status.setAttribute("role", "alert");
}

/** The invitation secret belongs to the departing session. */
function installSignOut(row, link) {
  const leave = row.installBrowserSignOut(() => {
    if (link) {
      link.cancel();
      history.replaceState({ signedOut: true }, "", "/join");
    }
  });
  signOut.onclick = async (event) => {
    if (!event.isTrusted) return;
    signOut.disabled = pattern.inert = true;
    try {
      await leave();
    } catch {
      signOut.disabled = pattern.inert = false;
      report("Could not sign out of Web Weaver. Please try again.");
    }
  };
}

/** A damaged device record must still be removable from this browser. */
async function refreshSignOut(DeviceIdentity) {
  try {
    signOut.hidden = !await DeviceIdentity.restore(
      localStorage,
      undefined,
      identity,
    );
  } catch {
    signOut.hidden = false;
  }
}

/** Only the browser sees the fragment. Reject it before loading the client. */
async function openSpace(row, deployment) {
  const url = new URL(location.href);
  if (url.href.includes("#")) {
    history.replaceState(null, "", url.pathname + url.search);
    report("Invalid space link.");
    return;
  }
  const address = url.searchParams.get("address");
  const device = await row.signInForMount(deployment).catch(async (error) => {
    await refreshSignOut(row.DeviceIdentity);
    throw error;
  });
  signOut.hidden = false;
  const mount = await row.mountAddress(pattern, address, {
    deployment,
    device,
    assets: { worker, wasm },
    onTitleChange(title) {
      document.title = title ? title + " · Web Weaver" : "Web Weaver";
    },
    onError: () => report("The space could not display an update."),
  });
  if (status.role === "status") status.textContent = "";
  addEventListener("pagehide", () => mount.close(), { once: true });
  const end = await mount.ended;
  if (end.kind !== "closed") {
    report("Session ended. Reopen the space to reconnect.");
  }
}

/** Keeps the invitation out of navigation, including on rejected links. */
async function start() {
  const initial = location.href;
  const joining = /^\/join(?:\/|$)/.test(location.pathname);
  if (initial === location.origin + "/join" && history.state?.signedOut) {
    status.textContent = "Signed out. Reopen the invitation link to sign in.";
    return;
  }
  if (joining) history.replaceState(null, "", "/join");
  const row = await import(main);
  const deployment = { base: new URL(base), identity };
  const link = row.invitationForMount(deployment, initial, (address) => {
    const target = new URL("/space", location.origin);
    target.searchParams.set("address", address);
    location.replace(target);
  });
  installSignOut(row, link);
  if (!link) return openSpace(row, deployment);
  await refreshSignOut(row.DeviceIdentity);
  showInvitation(link, row);
}

/** Untrusted invitation text is displayed as text beside its authenticated issuer. */
function showInvitation(link, row) {
  document.title = "Join a space · Web Weaver";
  pattern.className = "invitation";
  status.textContent = "";
  const heading = document.createElement("h1");
  heading.textContent = "Join a space";
  const address = document.createElement("p");
  address.className = "target";
  address.textContent = link.address;
  const details = document.createElement("div");
  details.className = "terms";
  details.setAttribute("aria-live", "polite");
  details.textContent =
    "Sign in to preview this invitation. You can decide whether to join after reviewing it.";
  const action = document.createElement("button");
  action.textContent = "Preview invitation";
  const cancel = document.createElement("button");
  cancel.textContent = "Cancel";
  pattern.replaceChildren(heading, address, details, action, cancel);
  let timer;
  function finish(message) {
    clearTimeout(timer);
    link.cancel();
    pattern.replaceChildren();
    status.textContent = message;
  }
  function expired() {
    if (Date.now() < link.expiresAt()) return false;
    finish("This invitation preview expired. Reopen your invitation link.");
    return true;
  }
  function scheduleExpiry() {
    clearTimeout(timer);
    timer = setTimeout(expired, link.expiresAt() - Date.now());
  }
  scheduleExpiry();
  addEventListener("pagehide", () => clearTimeout(timer), { once: true });
  cancel.onclick = () => finish("Invitation dismissed.");
  action.onclick = async (event) => {
    if (!event.isTrusted || expired()) return;
    signOut.disabled = action.disabled = true;
    details.textContent = "Opening invitation…";
    try {
      const terms = await link.preview();
      signOut.hidden = false;
      if (!action.isConnected || expired()) return;
      scheduleExpiry();
      if (terms) {
        details.textContent = [
          terms.note,
          "From " + terms.issuer,
          ...row.invitationClaims(terms),
          "Role " + terms.role,
          "Expires " + new Date(Number(terms.expires)).toLocaleString(),
        ].join("\n\n");
        action.textContent = "Join";
      } else {
        details.textContent =
          "You already started joining this space. Finish recording your membership.";
        action.textContent = "Resume join";
      }
      action.onclick = async (event) => {
        if (!event.isTrusted || expired()) return;
        clearTimeout(timer);
        signOut.disabled = cancel.disabled = action.disabled = true;
        action.textContent = "Joining…";
        try {
          await link.join();
        } catch {
          signOut.disabled = false;
          finish(
            "Could not finish joining. Reopen the invitation with the same identity to try again.",
          );
        }
      };
    } catch {
      await refreshSignOut(row.DeviceIdentity);
      details.textContent =
        "Invitation unavailable. Check your sign-in and the link, then try again.";
    } finally {
      signOut.disabled = action.disabled = false;
    }
  };
}

start().catch((error) => {
  if (location.pathname === "/join") {
    report(
      error.message === "Unsupported deployment"
        ? "Web Weaver does not support this invitation server."
        : "Invalid or expired invitation.",
    );
    return;
  }
  report(
    error.message === "Address not found"
      ? "Space not found or you do not have access."
      : error.message === "Sign-in canceled"
      ? "Sign-in canceled."
      : "Could not open the space. Check your connection and try again.",
  );
});
