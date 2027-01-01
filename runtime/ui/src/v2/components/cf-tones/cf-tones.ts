/** Plays a short sequence of tones locally on a listener's press. */

import { ContextConsumer } from "@lit/context";
import { css, html } from "lit";

import { BaseElement } from "../../core/base-element.ts";
import { soundPreference } from "./preference.ts";

/** Parses up to 16 frequencies. A malformed sequence plays nothing. */
function frequencies(notes: string): number[] {
  if (typeof notes !== "string" || notes.length > 128) return [];
  const values = notes.trim().split(/\s+/).map(Number);
  return values.length <= 16 && values.every((hz) => hz >= 20 && hz <= 4000)
    ? values
    : [];
}

/**
 * Plays only when the listener presses Play. Muting ends a sequence in progress.
 *
 * @element cf-tones
 * @attr notes - Space-separated frequencies in hertz.
 * @example <cf-tones notes="440"></cf-tones>
 */
export class CFTones extends BaseElement {
  #audio?: AudioContext;
  #localMute = false;
  #failed = false;
  #preference = new ContextConsumer(this, {
    context: soundPreference,
    subscribe: true,
    callback: (choice) => {
      if (choice.muted) this.#stop();
    },
  });

  /** Frequencies in playback order. */
  declare notes: string;

  /** Constructs an instance with no sound selected. */
  constructor() {
    super();
    this.notes = "";
  }

  /** @inheritDoc */
  override disconnectedCallback() {
    this.#stop();
    super.disconnectedCallback();
  }

  /** @inheritDoc */
  override render() {
    const muted = this.#preference.value?.muted ?? this.#localMute;
    const empty = !frequencies(this.notes).length;
    return html`
      <button type="button" @click=${this.#play} ?disabled=${empty || muted}>
        Play
      </button>
      <button type="button" @click=${this.#toggle}>
        ${muted ? "Unmute sounds" : "Mute sounds"}
      </button>
      ${this.#failed ? html`<span role="status">Cannot play sound</span>` : ""}
    `;
  }

  #toggle(event: Event) {
    event.stopPropagation();
    this.#stop();
    const preference = this.#preference.value;
    if (preference) preference.toggle();
    else {
      this.#localMute = !this.#localMute;
      this.requestUpdate();
    }
  }

  #stop() {
    const audio = this.#audio;
    this.#audio = undefined;
    if (audio) void audio.close();
  }

  /** Starts one bounded sequence and closes the audio graph at its end. */
  async #play(event: Event) {
    event.stopPropagation();
    if (this.#preference.value?.muted ?? this.#localMute) return;
    const notes = frequencies(this.notes);
    if (!notes.length || !this.isConnected) return;
    this.#stop();
    this.#failed = false;
    this.requestUpdate();
    let audio: AudioContext | undefined;
    try {
      audio = this.#audio = new AudioContext();
      await audio.resume();
      if (audio !== this.#audio) return;
      const tone = audio.createOscillator();
      const gain = audio.createGain();
      tone.connect(gain).connect(audio.destination);
      const start = audio.currentTime;
      for (const [index, hz] of notes.entries()) {
        const at = start + index * 0.2;
        tone.frequency.setValueAtTime(hz, at);
        gain.gain.setValueAtTime(0, at);
        gain.gain.linearRampToValueAtTime(0.08, at + 0.01);
        gain.gain.linearRampToValueAtTime(0, at + 0.19);
      }
      tone.onended = () => {
        if (audio === this.#audio) this.#stop();
      };
      tone.start(start);
      tone.stop(start + notes.length * 0.2);
    } catch {
      if (this.#audio !== audio) return;
      this.#stop();
      this.#failed = true;
      this.requestUpdate();
    }
  }

  static override properties = { notes: { type: String } };

  static override styles = [
    BaseElement.baseStyles,
    css`
      :host {
        display: inline-flex;
        flex-wrap: wrap;
        gap: var(--cf-spacing-2, 0.5rem);
        align-items: center;
      }
      :host,
      *,
      *::before,
      *::after {
        box-sizing: border-box;
      }
      button {
        font: inherit;
        color: inherit;
        background: var(--cf-theme-color-surface, var(--cf-color-surface,
          transparent));
        border: 1px solid currentColor;
        border-radius: var(--cf-radius-md, 0.5rem);
        padding: 0.4em 0.75em;
      }
      button:disabled {
        opacity: 0.55;
      }
    `,
  ];
}
