/** One-use root prompts for device registration and delegation changes. */

import type { EndSession } from "@commonfabric/client/protocol";
import {
  browserGrantLifetimeMs,
  connectDevice,
  createPersonaControl,
  type Deployment,
  type DeviceConnection,
  DeviceIdentity,
  DirectoryBusy,
  ensurePersonalRoot,
  generateRecoveryPhrase,
  readKeyFile,
  type RecordStatement,
  registerHome,
  resolveSettled,
  type RootPrompt,
  RowDisconnected,
  RowUnavailable,
  signingKeyFromRecoveryPhrase,
  signingKeyFromSeed,
} from "@commonfabric/lib-shell/row";

import {
  consumeDeviceLinkFragment,
  type DeviceLinkFragment,
} from "../lib/device-link.ts";
import { element } from "./controls.ts";
import { openDirectory } from "./membership.ts";
import { brandMark } from "./navigation.ts";

const invalidLink =
  "That sign-in link was invalid and has been cleared from the address bar.";

/** Requires a gesture in the visible dialog before accepting a credential. */
function button(label: string, run: () => void) {
  const control = element("button", label);
  control.onclick = (event) => {
    if (event.isTrusted && control.closest("dialog:modal")) run();
  };
  return control;
}

/** Gives each prompt its own controls and clears them on every transition. */
function identityDialog(register: boolean, current?: string, renewing = false) {
  const result = Promise.withResolvers<
    Awaited<ReturnType<RootPrompt>> | undefined
  >();
  const dialog = element("dialog");
  dialog.setAttribute("aria-labelledby", "identity-title");
  const style = element(
    "style",
    `
    .row-auth { box-sizing:border-box; width:min(28rem,94vw); padding:1.5rem;
      color:var(--font-color); background:var(--shell-surface); border-radius:1rem;
      font:1rem/1.45 system-ui; border:1px solid var(--shell-divider); box-shadow:0 12px 36px #133b3210 }
    .row-auth::backdrop { background:var(--bg-primary) }
    .row-shell ~ .row-auth::backdrop { background:var(--shell-overlay-bg) }
    .row-auth .row-brand { display:flex; align-items:center; gap:.6rem;
      font-size:.875rem; font-weight:600; margin-bottom:1.5rem }
    .row-auth svg { display:block }
    .row-auth input::file-selector-button { background:var(--shell-highlight); color:var(--shell-accent);
      border:none; border-radius:5px; padding:.4rem .6rem; cursor:pointer;
      font:inherit; font-weight:550; margin-right:.6rem }
    .row-auth h2 { margin:0; font-size:1.35rem }
    .row-auth p { margin:.75rem 0 }
    .row-auth button, .row-auth textarea, .row-auth input[type=file] {
      display:block; box-sizing:border-box; width:100%; font:inherit;
      border:1px solid light-dark(#a4b6b7,#64748b); border-radius:.5rem; padding:.6rem; margin:.6rem 0 }
    .row-auth button { cursor:pointer; color:inherit; background:var(--shell-highlight); font-weight:600 }
    .row-auth button.primary { background:var(--shell-action); color:white; border-color:transparent }
    .row-auth button:disabled { opacity:.5; cursor:default }
    .row-auth button:hover:enabled { border-color:var(--font-color) }
    .row-auth code { display:block; overflow-wrap:anywhere; font-size:.9rem }
    .row-auth [role=alert] { color:var(--shell-danger) }
    .row-auth .words { padding:1rem; background:var(--shell-highlight); border-radius:.5rem;
      font:1rem/1.8 var(--font-primary); user-select:all }
    .row-auth label { display:block; margin-top:1rem; font-weight:500 }
  `,
  );
  dialog.className = "row-auth";
  const title = element("h2");
  title.id = "identity-title";
  const notice = element("p");
  notice.setAttribute("role", "alert");
  const input = element("textarea");
  const file = element("input");
  const words = element("p");
  const cancel = () => result.resolve(undefined);
  let entropy: Uint8Array | undefined;
  let method: "key" | "create" | "recover" = "key";

  /** Releases the previous screen's credentials before rendering another. */
  function clear() {
    entropy?.fill(0);
    entropy = undefined;
    input.value = "";
    file.value = "";
    words.textContent = "";
    notice.textContent = "";
    dialog.replaceChildren();
  }

  function screen(heading: string, ...content: HTMLElement[]) {
    title.textContent = heading;
    const brand = element("div", "Common Fabric");
    brand.className = "row-brand";
    brand.prepend(brandMark());
    dialog.replaceChildren(style, brand, title, ...content);
    dialog.scrollTop = 0;
  }

  /** Keeps validation failures in the prompt so the user can correct them. */
  function submit(phrase: string, action: "create" | "recover") {
    try {
      const root = signingKeyFromRecoveryPhrase(phrase);
      method = action;
      result.resolve(root);
    } catch (error) {
      notice.textContent = error instanceof Error
        ? error.message
        : "Invalid recovery phrase.";
    }
  }

  /** Presents the only copy of a new phrase until the user saves it. */
  function create() {
    clear();
    const { phrase, did } = generateRecoveryPhrase();
    words.className = "words";
    words.textContent = phrase;
    const copy = button("Copy phrase", async () => {
      try {
        await navigator.clipboard.writeText(words.textContent);
        copy.textContent = "Copied";
      } catch {
        if (copy.isConnected) {
          notice.textContent = "Select the words and copy them manually.";
        }
      }
    });
    const saved = element("input");
    saved.type = "checkbox";
    const label = element("label");
    label.append(saved, " I've saved my recovery phrase");
    const confirm = button("Create identity & sign in", () => {
      if (saved.checked) submit(words.textContent, "create");
    });
    confirm.disabled = true;
    confirm.className = "primary";
    saved.onchange = () => confirm.disabled = !saved.checked;
    screen(
      "Save your recovery phrase",
      element(
        "p",
        "Keep these 24 words private and in order. Anyone with them can sign in as you.",
      ),
      words,
      copy,
      notice,
      element("code", did),
      label,
      confirm,
      button("Back", () => methods()),
    );
  }

  /** Keeps file import available alongside the recovery options. */
  function methods(message = "") {
    clear();
    notice.textContent = message;
    const use = button("Use Passphrase", () => {
      clear();
      input.rows = 4;
      input.autocomplete = "off";
      input.autocapitalize = "off";
      input.spellcheck = false;
      input.setAttribute("autocorrect", "off");
      input.setAttribute("aria-label", "24-word recovery phrase");
      const submitPhrase = button(
        "Sign in with passphrase",
        () => submit(input.value, "recover"),
      );
      submitPhrase.className = "primary";
      screen(
        "Use Passphrase",
        element("p", "Enter your 24-word recovery phrase."),
        input,
        notice,
        submitPhrase,
        button("Back", () => methods()),
      );
      input.focus();
    });
    use.className = "primary";
    file.type = "file";
    file.setAttribute("aria-label", "Identity key file");
    file.onchange = async () => {
      const selected = file.files?.[0];
      if (!selected) return;
      try {
        const key = await readKeyFile(selected);
        if (file.files?.[0] === selected) result.resolve(key);
      } catch {
        if (file.files?.[0] !== selected) return;
        file.value = "";
        notice.textContent = "Choose a 32-byte identity key file.";
      }
    };
    const label = element("label", "Import Key File");
    label.append(file);
    screen(
      renewing
        ? "Renew access on this device"
        : register
        ? "Sign in on this device"
        : "Verify your identity",
      element(
        "p",
        renewing
          ? "Your device access expires within an hour. Sign in again to renew it for 30 days, or cancel to keep using your remaining time."
          : register
          ? "Only a delegated device key is saved in this browser."
          : "Use your recovery phrase or identity key file to authorize this change.",
      ),
      notice,
      use,
      ...(register && !renewing ? [button("Create New Identity", create)] : []),
      label,
      button("Cancel", cancel),
    );
    dialog.oncancel = cancel;
  }

  /** Replaces an unanswered prompt when another link arrives. */
  function show(link: DeviceLinkFragment) {
    if (link.kind !== "entropy") {
      methods(link.kind === "malformed" ? invalidLink : "");
    } else {
      clear();
      entropy = link.entropy;
      const did = signingKeyFromSeed(entropy.slice()).did;
      const back = () => current ? cancel() : methods();
      const accept = button("Sign in", () => {
        if (
          entropy && document.hasFocus() && navigator.userActivation.isActive
        ) {
          result.resolve(signingKeyFromSeed(entropy));
        }
      });
      accept.className = "primary";
      const decline = button("Cancel", back);
      decline.autofocus = true;
      screen(
        "Sign in with linked key?",
        element(
          "p",
          "Continue only if you created this link for your own identity.",
        ),
        element("code", did),
        ...(current && current !== did
          ? [
            element("p", "This will replace the identity on this device."),
            element("code", current),
          ]
          : []),
        accept,
        decline,
      );
      dialog.oncancel = (event) => {
        event.preventDefault();
        back();
      };
    }
    if (!dialog.open) {
      document.body.append(dialog);
      dialog.showModal();
    }
  }

  // A reconnect can replace the page while a link awaits confirmation.
  const observer = new MutationObserver(() => {
    if (!dialog.isConnected) cancel();
  });
  observer.observe(document.body, { childList: true });
  dialog.onclose = cancel;
  globalThis.addEventListener("pagehide", cancel, { once: true });
  const answer = result.promise.finally(() => {
    globalThis.removeEventListener("pagehide", cancel);
    observer.disconnect();
    clear();
    dialog.close();
    dialog.remove();
  });
  return {
    show,
    answer,
    get method() {
      return method;
    },
  };
}

/** Requests an existing root for just one issuance or revocation. */
export const promptRoot: RootPrompt = async () => {
  const prompt = identityDialog(false);
  prompt.show({ kind: "absent" });
  const key = await prompt.answer;
  if (!key) throw new Error("Authorization canceled");
  return key;
};

/**
 * Opens the first device session during enrollment. On a monolithic server
 * (which advertises `"release-session"`), the enrollment handshake establishes
 * the personal space synchronously. On a distributed router, `Open` terminates
 * without creating storage, so a fresh sign-in probes the personal space and
 * falls back to `registerHome` before reconnecting. The probe waits while the
 * space is moving or waking, and throws `DirectoryBusy` if that takes too long.
 */
export async function openEnrolledConnection(
  server: Deployment,
  root: Awaited<ReturnType<RootPrompt>>,
  candidate: DeviceIdentity,
  renewing: boolean,
  options: {
    end?: (message: EndSession) => Promise<void>;
    firstView?: string;
    connect?: typeof connectDevice;
    establish?: typeof registerHome;
  } = {},
): Promise<DeviceConnection> {
  const openDevice = options.connect ?? connectDevice;
  const establishHome = options.establish ?? registerHome;
  let connection: DeviceConnection | undefined;
  const connect = () =>
    openDevice(
      server,
      candidate,
      candidate.principal,
      (message) => options.end?.(message) ?? Promise.resolve(),
      options.firstView,
    );
  const establishAndReconnect = async () => {
    connection?.socket.close();
    connection = undefined;
    await establishHome(server, root);
    connection = await connect();
  };
  let opened: DeviceConnection;
  try {
    opened = await connect();
  } catch (error) {
    if (
      !renewing && error instanceof Error &&
      error.message === "Session ended (authentication)"
    ) {
      await establishAndReconnect();
      return connection!;
    }
    throw error;
  }
  connection = opened;
  if (!renewing && !opened.welcome.offers?.includes("release-session")) {
    let personalSpaceMissing = false;
    try {
      const resolved = await resolveSettled(
        opened.driver,
        `cf://${server.base.host}/${candidate.principal}/~space`,
      );
      if (resolved.kind === "unavailable") throw new DirectoryBusy();
      personalSpaceMissing = resolved.kind === "notFound";
    } catch (error) {
      if (
        error instanceof RowUnavailable ||
        error instanceof RowDisconnected
      ) {
        personalSpaceMissing = true;
      } else {
        throw error;
      }
    }
    if (personalSpaceMissing) {
      await establishAndReconnect();
    }
  }
  return connection;
}

/**
 * A new identity starts with one unnamed profile. Only its control statement
 * goes into Home. There is no public profile space or reads-for grant.
 * Look it up again on recovery before saving the new device.
 */
async function initialProfile(
  server: Deployment,
  device: DeviceIdentity,
  connection: DeviceConnection,
  generated: boolean,
) {
  const instance = await ensurePersonalRoot(server, connection);
  if (!instance) {
    if (generated) throw new Error("Personal directory not installed");
    return;
  }
  const home = await openDirectory(
    connection.driver,
    device.principal,
    instance,
  );
  const profiles = await home.personas();
  // Only the initial profile has control alone. Its label can change.
  const saved = profiles.filter((row) => !row.profileAddress && !row.readsFor);
  if (saved.length > 1) throw new Error("Ambiguous initial profile");
  if (saved.length || !generated) return saved[0]?.principal;
  const { principal, control } = await createPersonaControl(server, device);
  await home.recordPersona({
    principal,
    control: control.toBase64(),
    readsFor: "",
    profileAddress: "",
    label: "",
  });
  return principal;
}

/** Queues links during deployment discovery and handles later identity changes. */
export function deviceLogin(
  initial?: DeviceLinkFragment,
  report: (error: unknown) => void = reportError,
) {
  let pending: DeviceLinkFragment = initial ?? { kind: "absent" };
  let active: ReturnType<typeof identityDialog> | undefined;
  let remember: { server: Deployment; record: RecordStatement } | undefined;
  let now = () => BigInt(Date.now());

  function discardPending() {
    if (pending.kind === "entropy") pending.entropy.fill(0);
    pending = { kind: "absent" };
  }

  /** Scrubs a new fragment even when a prompt or deployment request is open. */
  function changed() {
    const link = consumeDeviceLinkFragment();
    if (link.kind === "absent") return;
    if (active) {
      active.show(link);
      return;
    }
    discardPending();
    pending = link;
    if (remember) {
      signIn(remember.server, remember.record).then((signed) => {
        signed?.connection?.socket.close();
        if (signed) location.reload();
      }).catch(report);
    }
  }

  // Only pages that supplied a link state accept subsequent sign-in links.
  if (initial) {
    globalThis.addEventListener("hashchange", changed);
    globalThis.addEventListener("pagehide", dispose, { once: true });
  }

  function dispose() {
    globalThis.removeEventListener("pagehide", dispose);
    globalThis.removeEventListener("hashchange", changed);
    discardPending();
  }

  /** Starts the delegation lifetime only once the user supplies a signer. */
  async function signIn(
    server: Deployment,
    record: RecordStatement,
    end?: (message: EndSession) => Promise<void>,
    firstView?: (device: DeviceIdentity) => string | undefined,
  ) {
    let connection: DeviceConnection | undefined;
    try {
      const current = await DeviceIdentity.restore(
        localStorage,
        now,
        server.identity,
      );
      const renewing = !!current && pending.kind === "absent";
      if (renewing && !current.needsRenewal) {
        return { device: current, connection };
      }
      active = identityDialog(true, current?.principal, renewing);
      active.show(pending);
      pending = { kind: "absent" };
      const root = await active.answer;
      if (!root) return;
      const method = active.method;
      if (renewing && root.did !== current.principal) {
        throw new Error("Renew access with the original identity.");
      }
      const device = await DeviceIdentity.link(
        localStorage,
        () => Promise.resolve(root),
        server.identity,
        { lifetimeMs: browserGrantLifetimeMs },
        record,
        now,
        {
          async open(candidate) {
            connection = await openEnrolledConnection(
              server,
              root,
              candidate,
              renewing,
              {
                end,
                firstView: method === "key" && !current?.initialPersona
                  ? firstView?.(candidate)
                  : undefined,
              },
            );
            // Imported keys can open their first view before Home responds.
            if (renewing) return current.initialPersona;
            if (method === "key") return;
            return await initialProfile(
              server,
              candidate,
              connection,
              method === "create",
            );
          },
        },
      );
      return { device, connection };
    } catch (error) {
      connection?.socket.close();
      throw error;
    } finally {
      active = undefined;
      discardPending();
    }
  }

  return {
    dispose,
    discardPending,
    async authenticate(
      server: Deployment,
      record: RecordStatement,
      end: (message: EndSession) => Promise<void>,
      firstView?: (device: DeviceIdentity) => string | undefined,
    ) {
      if (server.now) now = server.now;
      remember = { server, record };
      const signed = await signIn(server, record, end, firstView);
      if (signed) return signed;
      const device = await DeviceIdentity.restore(
        localStorage,
        now,
        server.identity,
      );
      if (!device) throw new Error("Sign-in canceled");
      return { device, connection: undefined };
    },
  };
}
