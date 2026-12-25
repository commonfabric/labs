/** Leaflet owns the map container for one connected lifetime. */

// @ts-types="@types/leaflet"
import L from "leaflet";
import type { PropertyValues } from "lit";

import type { CFMap } from "./cf-map.ts";
import { styles } from "./styles.ts";
import {
  clampZoom,
  DEFAULT_CENTER,
  DEFAULT_ZOOM,
  MoveOwnership,
  validateLatLng,
} from "./view-policy.ts";

/** Draws plain pins, reporting only selections and user-driven view changes. */
export function mountMap(host: CFMap, container: HTMLDivElement) {
  const sheet = document.createElement("style");
  sheet.textContent = styles;
  container.before(sheet);
  container.replaceChildren();
  const map = L.map(container, {
    zoomAnimation: false,
    trackResize: false,
    maxZoom: 18,
    zoomControl: false,
  });
  const controls = L.control.zoom();
  const pins = L.layerGroup().addTo(map);
  const moves = new MoveOwnership();
  const listeners = new AbortController();
  for (const type of ["pointerdown", "wheel", "keydown"]) {
    container.addEventListener(type, () => moves.input(), {
      capture: true,
      signal: listeners.signal,
    });
  }
  function emit(type: string, detail: Record<string, number>) {
    host.dispatchEvent(
      new CustomEvent(type, { bubbles: true, composed: true, detail }),
    );
  }
  let refitAfterGesture = false;
  map.on("movestart", () => moves.moveStarted());
  map.on("moveend", () => {
    if (moves.moveEnded() !== "person") return;
    if (host.interactive) {
      const { lat, lng } = map.getCenter().wrap();
      emit("cf-bounds-change", { lat, lng, zoom: map.getZoom() });
    }
    if (refitAfterGesture) {
      refitAfterGesture = false;
      fit();
    }
  });
  map.on("click", ({ latlng }) => {
    if (!host.interactive) return;
    const { lat, lng } = latlng.wrap();
    emit("cf-click", { lat, lng });
  });

  let awaitingSize = false;
  function fit() {
    awaitingSize = !container.clientWidth || !container.clientHeight;
    if (awaitingSize) return;
    moves.ownMove();
    map.fitBounds(
      L.latLngBounds(host.markers.map((pin) => validateLatLng(pin.position))),
      {
        padding: [24, 24],
        maxZoom: clampZoom(host.zoom ?? DEFAULT_ZOOM),
        animate: false,
      },
    );
  }

  function update(changed?: PropertyValues<CFMap>) {
    if (!changed || changed.has("interactive")) {
      for (
        const handler of [
          map.dragging,
          map.keyboard,
          map.boxZoom,
          map.doubleClickZoom,
          map.scrollWheelZoom,
          map.touchZoom,
        ]
      ) {
        if (host.interactive) handler.enable();
        else handler.disable();
      }
      if (host.interactive) controls.addTo(map);
      else controls.remove();
    }
    if (
      !changed || changed.has("markers") || changed.has("selection") ||
      changed.has("interactive")
    ) {
      pins.clearLayers();
      host.markers.forEach(({ position, title }, index) => {
        const selected = index === host.selection;
        const pin = L.marker(validateLatLng(position), {
          icon: L.divIcon({
            className: selected ? "map-pin selected" : "map-pin",
            iconSize: [20, 20],
          }),
          title: title ?? "Marker " + (index + 1),
          interactive: host.interactive,
          keyboard: host.interactive,
          autoPanOnFocus: false,
          zIndexOffset: selected ? 1000 : 0,
        });
        pin.on("click", () => {
          if (host.interactive) emit("cf-marker-click", { index });
        });
        pins.addLayer(pin);
      });
    }
    const frame = host.fitToBounds && host.markers.length > 0;
    if (!frame) awaitingSize = refitAfterGesture = false;
    // A gesture supersedes outstanding view values. An explicit request
    // to start fitting still applies after the gesture ends.
    if (moves.personMoving) {
      if (frame && changed?.has("fitToBounds")) refitAfterGesture = true;
      return;
    }
    if (
      frame &&
      (!changed || changed.has("markers") || changed.has("fitToBounds"))
    ) {
      fit();
      if (!awaitingSize) return;
    }
    if (!changed || changed.has("center") || changed.has("zoom")) {
      moves.ownMove();
      map.setView(
        !changed || changed.has("center")
          ? validateLatLng(host.center ?? DEFAULT_CENTER)
          : map.getCenter(),
        !changed || changed.has("zoom")
          ? clampZoom(host.zoom ?? DEFAULT_ZOOM)
          : map.getZoom(),
        { animate: false },
      );
    }
  }
  update();
  L.tileLayer("https://tile.openstreetmap.org/{z}/{x}/{y}.png", {
    maxZoom: 18,
    // The site refuses tiles to a page that names no origin.
    referrerPolicy: "origin",
    attribution:
      '&copy; <a href="https://www.openstreetmap.org/copyright">OpenStreetMap</a> contributors',
  }).addTo(map);
  const observer = new ResizeObserver(() => {
    const size = map.getSize();
    moves.resize(
      size.x !== container.clientWidth || size.y !== container.clientHeight,
      () => map.invalidateSize({ animate: false }),
    );
    if (awaitingSize && !moves.personMoving) fit();
  });
  observer.observe(container);
  return {
    update,
    close() {
      observer.disconnect();
      listeners.abort();
      map.remove();
      sheet.remove();
    },
  };
}
