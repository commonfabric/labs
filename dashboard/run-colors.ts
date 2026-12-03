/**
 * Chooses the color each workflow run on the runners page is shown in, so
 * that runs with similar titles get similar colors and runs from different
 * repositories get clearly different ones. The README's "Run colors" section
 * describes the method. cibar implements the same one, so the two choose
 * the same colors for the same runs claimed in the same order, but for
 * near-ties that floating-point rounding can settle differently.
 *
 * Everything here runs in the browser, handed to it by name by
 * runners-page.ts, so the class uses only its own members.
 */

/**
 * The colors runs are shown in, for each theme. Each palette has 32 colors
 * spread round the OKLCh hue circle, then two neutral ones. Every color has
 * at least 3:1 contrast against the board's background, but for `#aa9500`,
 * at 2.9965:1 against the light board, and the colors are
 * spread as far apart as the generator could for small marks. The order
 * matters: ties go to the lowest index.
 */
export const RUN_PALETTES = {
  dark: [
    "#ff2000",
    "#606a00",
    "#00ff00",
    "#00ffbf",
    "#0095ff",
    "#8a0bff",
    "#ff75ca",
    "#bf7595",
    "#ffaa00",
    "#dfea00",
    "#008000",
    "#007560",
    "#95caff",
    "#0055ff",
    "#ff00ff",
    "#ffb5ca",
    "#ff8055",
    "#b5aa0b",
    "#2bbf00",
    "#60f4ff",
    "#006a9f",
    "#bf9fff",
    "#b52b8a",
    "#ff0075",
    "#9f6000",
    "#ffdf80",
    "#aadf80",
    "#00bf95",
    "#20aabf",
    "#7555aa",
    "#bf60ff",
    "#bf3535",
    "#ffffff",
    "#898989",
  ],
  light: [
    "#ff5500",
    "#759f00",
    "#355500",
    "#409fb5",
    "#0b60ff",
    "#354a80",
    "#ff35ea",
    "#9f0b55",
    "#bf8060",
    "#806000",
    "#00aa60",
    "#006a55",
    "#4a8aff",
    "#aa00ff",
    "#ea4a9f",
    "#ff004a",
    "#753520",
    "#aa9500",
    "#00aa00",
    "#0b758a",
    "#0b40aa",
    "#b575f4",
    "#9f15aa",
    "#d55555",
    "#d57500",
    "#758a4a",
    "#007500",
    "#009f8a",
    "#4080bf",
    "#0020df",
    "#9f6095",
    "#9f0000",
    "#000000",
    "#828282",
  ],
};

/** A run's color, and its generation, which says how its ball is drawn. */
export interface RunColor {
  readonly color: string;
  readonly generation: number;
}

/**
 * Which color, and which generation, each run on the board holds. A
 * generation is a copy of the palette drawn with a different pattern. A run
 * that is claimed takes the free color that best fits the runs already on
 * the board, from the lowest generation with a free color, and keeps it until
 * it is released. Generations 3 and later are drawn alike, so two runs can
 * look the same only once more than 136 have held colors at the same time.
 */
export class RunColors {
  #palette: readonly string[];
  #lab: number[][];
  #hues: (number | null)[];
  #scale: number;
  /** Each run held, by its ID, in the order they were claimed. */
  #held = new Map<string, { words: string[]; index: number; generation: number }>();

  /** Constructs an instance that gives out the colors of `palette`. */
  constructor(palette: readonly string[]) {
    this.#palette = palette;
    const linear = palette.map((hex) => RunColors.#linear(hex));
    this.#lab = linear.map((rgb) => RunColors.#toLab(rgb));
    this.#hues = linear.map((rgb) => RunColors.#hue(rgb));
    const distances = this.#lab.flatMap((p, i) => this.#lab.slice(i + 1).map((q) => RunColors.#distance(p, q)))
      .sort((a, b) => a - b);
    this.#scale = distances[distances.length >> 1];
  }

  //
  // Instance members
  //

  /** The palette it gives out. */
  get palette(): readonly string[] {
    return this.#palette;
  }

  /**
   * Returns the color of run `id`, titled `title`, claiming one for it if it
   * holds none.
   */
  claim(id: string, title: string): RunColor {
    let held = this.#held.get(id);
    if (held === undefined) {
      const words = RunColors.#words(title);
      const own = RunColors.ownColor(title);
      const n = this.#palette.length;
      const others = [...this.#held.values()].map((other) => ({
        hue: this.#hues[other.index],
        shared: RunColors.#shared(words, other.words),
      }));
      const taken = new Set([...this.#held.values()].map((other) => other.generation * n + other.index));
      let generation = 0;
      while (this.#palette.every((_, i) => taken.has(generation * n + i))) generation++;
      let best = -1;
      let bestCost = Infinity;
      this.#lab.forEach((lab, i) => {
        if (taken.has(generation * n + i)) return;
        let cost = 0.03 * (RunColors.#distance(lab, own) / this.#scale) ** 2;
        for (const other of others) {
          const error = (RunColors.#hueDifference(this.#hues[i], other.hue) - 90 * 0.5 ** other.shared) / 180;
          if (error < 0 || other.shared > 0) cost += error ** 2;
        }
        if (cost < bestCost) {
          bestCost = cost;
          best = i;
        }
      });
      held = { words, index: best, generation };
      this.#held.set(id, held);
    }
    return this.color(id);
  }

  /** Releases run `id`'s color, if it holds one. */
  release(id: string): void {
    this.#held.delete(id);
  }

  /**
   * Releases the colors of runs not in `runs`, and claims colors for the new
   * ones, in the order GitHub numbered them, so that the oldest claims first.
   */
  update(runs: readonly { readonly id: string; readonly title: string }[]): void {
    const present = new Set(runs.map((run) => run.id));
    for (const id of [...this.#held.keys()]) if (!present.has(id)) this.release(id);
    const fresh = runs.filter((run) => !this.#held.has(run.id))
      .sort((a, b) => a.id.length - b.id.length || (a.id < b.id ? -1 : a.id > b.id ? 1 : 0));
    for (const run of fresh) this.claim(run.id, run.title);
  }

  /** Returns the color of run `id`, which it must hold. */
  color(id: string): RunColor {
    const held = this.#held.get(id);
    if (held === undefined) throw new Error(`run ${id} has no color`);
    return { color: this.#palette[held.index], generation: held.generation };
  }

  //
  // Static members
  //

  /**
   * Returns a color, as CIELAB, worked out from `title` alone. It breaks ties
   * between colors that fit the board equally well, and keeps a title's
   * color much the same from one day to the next. The first code point picks
   * one of 26 slices of the OKLCh hue circle; then each word, hashed with
   * those before it, moves the hue and lightness, each word by less than the
   * one before.
   */
  static ownColor(title: string): number[] {
    const mix = (x: number) => {
      x = Math.imul(x ^ (x >>> 16), 0x7feb352d);
      x = Math.imul(x ^ (x >>> 15), 0x846ca68b);
      return (x ^ (x >>> 16)) >>> 0;
    };
    let hash = 0x811c9dc5;
    let hue = (360 / 26) * ((title.codePointAt(0) ?? 0) % 26);
    let l = 0;
    RunColors.#words(title).forEach((word, k) => {
      for (const character of `${word} `) hash = Math.imul(hash ^ character.codePointAt(0)!, 0x01000193) >>> 0;
      const a = mix(hash);
      const b = mix(a ^ 0x9e3779b9);
      const dh = a / 2 ** 31 - 1;
      const dl = b / 2 ** 31 - 1;
      if (k === 0) {
        hue += 0.4 * (360 / 26) * dh;
        l = dl;
      } else {
        hue += 50 * dh * 0.7 ** (k - 1);
        l += dl * 0.7 ** (k - 1);
      }
    });
    const t = (((l + 1) / 2 % 2) + 2) % 2;
    const lightness = 0.5 + 0.35 * (t <= 1 ? t : 2 - t);
    const angle = (((hue % 360) + 360) % 360) * Math.PI / 180;
    // OKLCh to linear sRGB, with the chroma reduced until the color fits.
    const linear = (chroma: number) => {
      const a = chroma * Math.cos(angle);
      const b = chroma * Math.sin(angle);
      const long = (lightness + 0.3963377774 * a + 0.2158037573 * b) ** 3;
      const medium = (lightness - 0.1055613458 * a - 0.0638541728 * b) ** 3;
      const short = (lightness - 0.0894841775 * a - 1.2914855480 * b) ** 3;
      return [
        4.0767416621 * long - 3.3077115913 * medium + 0.2309699292 * short,
        -1.2684380046 * long + 2.6097574011 * medium - 0.3413193965 * short,
        -0.0041960863 * long - 0.7034186147 * medium + 1.7076147010 * short,
      ];
    };
    const fits = (chroma: number) => linear(chroma).every((v) => v >= 0 && v <= 1);
    let chroma = 0.12;
    if (!fits(chroma)) {
      let low = 0;
      let high = chroma;
      for (let i = 0; i < 20; i++) {
        const middle = (low + high) / 2;
        if (fits(middle)) low = middle;
        else high = middle;
      }
      chroma = low;
    }
    return RunColors.#toLab(linear(chroma).map((v) => Math.min(1, Math.max(0, v))));
  }

  /**
   * Returns black or white, as `#rrggbb`, whichever contrasts more with
   * `color`, for a mark drawn on a ball of that color.
   */
  static ink(color: string): string {
    const [r, g, b] = RunColors.#linear(color);
    return 0.2126 * r + 0.7152 * g + 0.0722 * b > 0.179 ? "#000000" : "#ffffff";
  }

  /** Helper for the color conversions, which turns a `#rrggbb` color into linear sRGB. */
  static #linear(color: string): number[] {
    return [1, 3, 5].map((i) => {
      const v = parseInt(color.slice(i, i + 2), 16) / 255;
      return v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4;
    });
  }

  /** Helper for the color conversions, which turns linear sRGB into CIELAB, with the D65 white point. */
  static #toLab([r, g, b]: readonly number[]): number[] {
    const x = (0.4124564 * r + 0.3575761 * g + 0.1804375 * b) / 0.95047;
    const y = 0.2126729 * r + 0.7151522 * g + 0.0721750 * b;
    const z = (0.0193339 * r + 0.1191920 * g + 0.9503041 * b) / 1.08883;
    const f = (t: number) => (t > 216 / 24389 ? Math.cbrt(t) : (24389 / 27 * t + 16) / 116);
    return [116 * f(y) - 16, 500 * (f(x) - f(y)), 200 * (f(y) - f(z))];
  }

  /** Helper for the constructor, which returns the OKLCh hue of linear sRGB in degrees, or `null` for a neutral color. */
  static #hue([r, g, b]: readonly number[]): number | null {
    const l = Math.cbrt(0.4122214708 * r + 0.5363015887 * g + 0.0514459929 * b);
    const m = Math.cbrt(0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b);
    const s = Math.cbrt(0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b);
    const a = 1.9779984951 * l - 2.4285922050 * m + 0.4505937099 * s;
    const bb = 0.0259040371 * l + 0.7827717662 * m - 0.8086757660 * s;
    return Math.sqrt(a * a + bb * bb) < 0.02 ? null : (Math.atan2(bb, a) * 180 / Math.PI + 360) % 360;
  }

  /**
   * Helper for `claim()`, which returns the angle between two hues, the
   * neutral colors counting as one hue as far as can be from every other.
   */
  static #hueDifference(a: number | null, b: number | null): number {
    if (a === null || b === null) return a === b ? 0 : 180;
    const d = Math.abs(a - b) % 360;
    return d > 180 ? 360 - d : d;
  }

  /**
   * Helper for `claim()` and the constructor, which returns how different two
   * CIELAB colors look on a 12-pixel ball, as Stone, Szafir and Setlur's
   * "An Engineering Model for Color Difference as a Function of Size" (2014)
   * has it: half of viewers notice a difference of 1.
   */
  static #distance(p: readonly number[], q: readonly number[]): number {
    // A square root rather than `Math.hypot()`, which engines round
    // differently, so that cibar's copy gets the same results.
    const degrees = 12 * 0.0213;
    const l = (p[0] - q[0]) / ((10.16 + 1.5 / degrees) / 2);
    const a = (p[1] - q[1]) / ((10.68 + 3.08 / degrees) / 2);
    const b = (p[2] - q[2]) / ((10.7 + 5.74 / degrees) / 2);
    return Math.sqrt(l * l + a * a + b * b);
  }

  /** Helper for `claim()` and `ownColor()`, which splits a title into words. */
  static #words(title: string): string[] {
    return title.split(/\s+/).filter((word) => word !== "");
  }

  /** Helper for `claim()`, which returns how many leading words `a` and `b` share. */
  static #shared(a: readonly string[], b: readonly string[]): number {
    let k = 0;
    while (k < a.length && k < b.length && a[k] === b[k]) k++;
    return k;
  }
}
