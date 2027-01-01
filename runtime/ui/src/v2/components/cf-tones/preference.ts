/** Shares one listener's mute choice across the sound controls of a page. */

import { ContextProvider, createContext } from "@lit/context";

/** The host owns the choice so a template cannot turn the sound back on. */
interface SoundPreference {
  /** Whether the page's tones are silent. */
  readonly muted: boolean;

  /** Changes the choice for this listener. */
  toggle(): void;
}

/** Sound preference of the enclosing page. */
export const soundPreference = createContext<SoundPreference>(
  Symbol.for("cf.sound-preference"),
);

/** Remembers the listener's choice for this instance in this browser. */
export function provideSoundPreference(
  root: HTMLElement,
  principal: string,
  space: string,
  instance: string,
) {
  const key = `cf:mute:${principal}:${space}:${instance}`;
  let muted = false;
  try {
    muted = localStorage.getItem(key) === "1";
  } catch {
    // A browser can disable storage. The choice still applies to this mount.
  }

  function toggle() {
    muted = !muted;
    provider.setValue({ muted, toggle });
    try {
      if (muted) localStorage.setItem(key, "1");
      else localStorage.removeItem(key);
    } catch {
      // The browser can refuse a write even where it allowed the read.
    }
  }

  const provider = new ContextProvider(root, {
    context: soundPreference,
    initialValue: { muted, toggle },
  });
}
