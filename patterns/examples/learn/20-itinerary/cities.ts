/** Where a city is, and which clock it has. */
export interface City {
  /** The name of its time zone in the IANA database. */
  zone: string;
  /** Degrees to the north of the equator. */
  lat: number;
  /** Degrees to the east of Greenwich. */
  lng: number;
}

/** The cities that a trip can go to. The form in `main.tsx` lists them too. */
export function cityOf(name: string): City {
  switch (name) {
    case "Apia":
      return { zone: "Pacific/Apia", lat: -13.8, lng: -171.8 };
    case "Auckland":
      return { zone: "Pacific/Auckland", lat: -36.8, lng: 174.8 };
    case "Bangkok":
      return { zone: "Asia/Bangkok", lat: 13.8, lng: 100.5 };
    case "Buenos Aires":
      return { zone: "America/Argentina/Buenos_Aires", lat: -34.6, lng: -58.4 };
    case "Cairo":
      return { zone: "Africa/Cairo", lat: 30, lng: 31.2 };
    case "Cape Town":
      return { zone: "Africa/Johannesburg", lat: -33.9, lng: 18.4 };
    case "Delhi":
      return { zone: "Asia/Kolkata", lat: 28.6, lng: 77.2 };
    case "Honolulu":
      return { zone: "Pacific/Honolulu", lat: 21.3, lng: -157.9 };
    case "Kathmandu":
      return { zone: "Asia/Kathmandu", lat: 27.7, lng: 85.3 };
    case "Lisbon":
      return { zone: "Europe/Lisbon", lat: 38.7, lng: -9.1 };
    case "London":
      return { zone: "Europe/London", lat: 51.5, lng: -0.1 };
    case "Mexico City":
      return { zone: "America/Mexico_City", lat: 19.4, lng: -99.1 };
    case "Nairobi":
      return { zone: "Africa/Nairobi", lat: -1.3, lng: 36.8 };
    case "New York":
      return { zone: "America/New_York", lat: 40.7, lng: -74 };
    case "Paris":
      return { zone: "Europe/Paris", lat: 48.9, lng: 2.4 };
    case "Portland":
      return { zone: "America/Los_Angeles", lat: 45.5, lng: -122.7 };
    case "Reykjavik":
      return { zone: "Atlantic/Reykjavik", lat: 64.1, lng: -21.9 };
    case "San Francisco":
      return { zone: "America/Los_Angeles", lat: 37.8, lng: -122.4 };
    case "Singapore":
      return { zone: "Asia/Singapore", lat: 1.4, lng: 103.8 };
    case "Sydney":
      return { zone: "Australia/Sydney", lat: -33.9, lng: 151.2 };
    case "Tokyo":
      return { zone: "Asia/Tokyo", lat: 35.7, lng: 139.7 };
    case "Zurich":
      return { zone: "Europe/Zurich", lat: 47.4, lng: 8.5 };
    default:
      throw new Error("This city is not in the list.");
  }
}
