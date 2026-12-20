/**
 * Type definitions for the CF Map component
 */

/**
 * Represents a geographic coordinate with latitude and longitude
 */
export interface LatLng {
  lat: number;
  lng: number;
}

/**
 * Represents a geographic bounding box
 */
export interface Bounds {
  north: number; // max latitude
  south: number; // min latitude
  east: number; // max longitude
  west: number; // min longitude
}

/**
 * A selectable pin, identified by its position in the marker array.
 */
export interface MapMarker {
  /** Geographic location. */
  position: LatLng;
  /** Plain text shown when hovering over the pin. */
  title?: string;
}

/**
 * Represents a circle on the map
 *
 * Useful for coverage areas, approximate locations, or highlighting regions.
 */
export interface MapCircle {
  center: LatLng;
  radius: number; // meters

  // Styling
  color?: string;
  fillOpacity?: number;
  strokeWidth?: number;

  // Popup (same pattern as markers)
  title?: string;
  description?: string;
}

/**
 * Represents a polyline (path or route) on the map
 */
export interface MapPolyline {
  points: LatLng[];

  // Styling
  color?: string;
  strokeWidth?: number;
  dashArray?: string; // e.g., "5, 10" for dashed lines
}

/**
 * The combined data structure for all map features
 */
export interface MapValue {
  markers?: MapMarker[];
  circles?: MapCircle[];
  polylines?: MapPolyline[];
}
