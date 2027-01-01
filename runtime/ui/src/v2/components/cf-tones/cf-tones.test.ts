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
  readonly currentTime = 3;

  resume() {
    return Promise.resolve();
  }

  createOscillator() {
    return {
      connect: (gain: GainNode) => gain,
      frequency: {
        setValueAtTime: (hz: number) => Playback.frequencies.push(hz),
      },
      start: (at: number) => Playback.starts.push(at),
      stop: (at: number) => Playback.ends.push(at),
    };
  }

  createGain() {
    return {
      connect() {},
      gain: { setValueAtTime() {}, linearRampToValueAtTime() {} },
    };
  }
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
    Playback.starts = [];
    Playback.ends = [];
    Playback.frequencies = [];
    localStorage.clear();
  });

  it("plays on a press and stops all playing tones when the listener mutes the page", async () => {
    Object.defineProperty(globalThis, "AudioContext", {
      configurable: true,
      value: Playback,
    });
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
