/** A row map loads its drawing code only while attached to a browser document. */

import { html, LitElement, type PropertyValues } from "lit";

import type { mountMap } from "./map-layer.ts";
import type { LatLng, MapMarker } from "./types.ts";

/** A controlled map. A marker's index is its identity within this view. */
export class CFMap extends LitElement {
  /** @inheritDoc */
  static override properties = {
    markers: { attribute: false },
    center: { attribute: false },
    zoom: { type: Number },
    selection: { type: Number },
    fitToBounds: { type: Boolean },
    interactive: { type: Boolean },
  };

  /** Pins in display order. */
  declare markers: readonly MapMarker[];
  /** Requested center in degrees. */
  declare center?: LatLng;
  /** Requested Leaflet zoom level. */
  declare zoom?: number;
  /** Zero-based index of the highlighted pin. */
  declare selection?: number;
  /** Frames the pins when they change. */
  declare fitToBounds: boolean;
  /** Enables gestures and zoom controls. */
  declare interactive: boolean;

  #layer?: ReturnType<typeof mountMap>;
  #generation = 0;

  /** Constructs an instance. */
  constructor() {
    super();
    this.markers = [];
    this.interactive = true;
    this.fitToBounds = false;
  }

  /** @inheritDoc */
  override connectedCallback() {
    super.connectedCallback();
    if (!this.ownerDocument.defaultView?.ResizeObserver) return;
    void this.#load(++this.#generation);
  }

  /** @inheritDoc */
  override disconnectedCallback() {
    ++this.#generation;
    this.#layer?.close();
    this.#layer = undefined;
    super.disconnectedCallback();
  }

  async #load(generation: number) {
    try {
      // deno-lint-ignore cf-imports/no-inline-module-import -- Leaflet and its sheet are a separate browser asset.
      const { mountMap } = await import("./map-layer.ts");
      await this.updateComplete;
      if (generation !== this.#generation) return;
      this.#layer = mountMap(this, this.renderRoot.querySelector("div")!);
    } catch (error) {
      if (generation !== this.#generation) return;
      const container = this.renderRoot.querySelector("div");
      if (container) container.textContent = "Map unavailable";
      reportError(error);
    }
  }

  /** @inheritDoc */
  override updated(changed: PropertyValues<this>) {
    this.#layer?.update(changed);
  }

  /** @inheritDoc */
  override render() {
    return html`<div class="map-container"></div>`;
  }
}
