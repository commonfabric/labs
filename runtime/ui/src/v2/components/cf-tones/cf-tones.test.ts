// Install the document before Lit loads.
import "../../test-utils/dom.ts";

import { expect } from "@std/expect";
import { afterEach, describe, it } from "@commonfabric/test-support/test";

import { StandInAudioContext } from "../../test-utils/audio-context.ts";
import { CFTones } from "./cf-tones.ts";
import { provideSoundPreference } from "./preference.ts";

customElements.define("cf-tones", CFTones);

/** Records scheduled tones without connecting to the computer's speakers. */
class Playback extends StandInAudioContext {
  static starts: number[] = [];
  static ends: number[] = [];
  static frequencies: number[] = [];
  static oscillators: { onended?: () => void }[] = [];
  readonly currentTime = 3;

  resume() {
    return Promise.resolve();
  }

  createOscillator() {
    const tone = {
      onended: undefined,
      connect: (gain: GainNode) => gain,
      frequency: {
        setValueAtTime: (hz: number) => Playback.frequencies.push(hz),
      },
      start: (at: number) => Playback.starts.push(at),
      stop: (at: number) => Playback.ends.push(at),
    };
    Playback.oscillators.push(tone);
    return tone;
  }

  createGain() {
    return {
      connect() {},
      gain: { setValueAtTime() {}, linearRampToValueAtTime() {} },
    };
  }
}

/** Installs the audio context a press will open in this test. */
function installAudio(context = Playback) {
  Object.defineProperty(globalThis, "AudioContext", {
    configurable: true,
    value: context,
  });
}

/** Mounts a control inside its listener's page. */
async function add(root: HTMLElement) {
  const control = new CFTones();
  control.notes = "440";
  root.append(control);
  await control.updateComplete;
  const [play, mute] = control.renderRoot.querySelectorAll("button");
  return { control, play, mute };
}

describe("CFTones", () => {
  afterEach(() => {
    document.body.replaceChildren();
    Reflect.deleteProperty(globalThis, "AudioContext");
    StandInAudioContext.reset();
    Playback.oscillators = [];
    Playback.starts = [];
    Playback.ends = [];
    Playback.frequencies = [];
    localStorage.clear();
  });

  it("plays on a press and stops all playing tones when the listener mutes the page", async () => {
    installAudio();
    const page = document.createElement("div");
    provideSoundPreference(page, "Ada", "space", "app");
    document.body.append(page);
    const first = await add(page);
    const second = await add(page);
    expect(StandInAudioContext.made).toHaveLength(0);
    first.play.click();
    await first.control.updateComplete;
    expect(Playback.frequencies).toEqual([440]);
    expect(Playback.starts).toEqual([3]);
    expect(Playback.ends).toEqual([3.2]);
    expect(StandInAudioContext.made[0].state).toBe("running");
    second.mute.click();
    await first.control.updateComplete;
    expect(StandInAudioContext.made[0].state).toBe("closed");
    first.play.click();
    expect(StandInAudioContext.made).toHaveLength(1);
    first.mute.click();
    await first.control.updateComplete;
    first.play.click();
    await first.control.updateComplete;
    first.control.remove();
    expect(StandInAudioContext.made[1].state).toBe("closed");
  });

  it("closes the finished sound and lets a replacement play to its own end", async () => {
    installAudio();
    const { control, play } = await add(document.body);
    play.click();
    await control.updateComplete;
    play.click();
    await control.updateComplete;
    const [first, second] = Playback.oscillators;
    first.onended?.();
    expect(Playback.made[0].state).toBe("closed");
    expect(Playback.made[1].state).toBe("running");
    second.onended?.();
    expect(Playback.made[1].state).toBe("closed");
  });

  it("checks the current notes and mute choice even before the button redraws", async () => {
    installAudio();
    const { control, play, mute } = await add(document.body);
    control.notes = "440 ".repeat(33);
    play.click();
    await control.updateComplete;
    expect(play.disabled).toBe(true);
    expect(Playback.made).toHaveLength(0);
    control.notes = "440";
    await control.updateComplete;
    play.click();
    mute.click();
    play.click();
    await control.updateComplete;
    expect(Playback.made).toHaveLength(1);
    expect(Playback.made[0].state).toBe("closed");
    expect(Playback.starts).toEqual([]);
  });

  it("ignores a playback error that arrives after the listener mutes", async () => {
    const pending = Promise.withResolvers<void>();
    class Interrupted extends Playback {
      override resume() {
        return pending.promise;
      }
    }
    installAudio(Interrupted);
    const { control, play, mute } = await add(document.body);
    play.click();
    mute.click();
    pending.reject(new Error("Interrupted"));
    await expect(pending.promise).rejects.toThrow("Interrupted");
    await control.updateComplete;
    expect(Playback.made[0].state).toBe("closed");
    expect(control.renderRoot.querySelector('[role="status"]')).toBeNull();
  });

  it("shares the mute choice for this visit when the browser disables storage", async () => {
    const storage = Object.getOwnPropertyDescriptor(
      globalThis,
      "localStorage",
    )!;
    try {
      Object.defineProperty(globalThis, "localStorage", {
        configurable: true,
        get() {
          throw new DOMException("Storage disabled", "SecurityError");
        },
      });
      const page = document.createElement("div");
      provideSoundPreference(page, "Ada", "space", "app");
      document.body.append(page);
      const first = await add(page);
      first.mute.click();
      const second = await add(page);
      expect(second.play.disabled).toBe(true);
      second.mute.click();
      await first.control.updateComplete;
      expect(first.play.disabled).toBe(false);
    } finally {
      Object.defineProperty(globalThis, "localStorage", storage);
    }
  });

  it("reports missing audio support and still lets the listener mute the control", async () => {
    const { control, play, mute } = await add(document.body);
    play.click();
    await control.updateComplete;
    expect(control.renderRoot.querySelector('[role="status"]')?.textContent)
      .toBe("Cannot play sound");
    mute.click();
    await control.updateComplete;
    expect(play.disabled).toBe(true);
  });
});
