/** What a network keeps, and what each browser tab keeps to itself. */

import type {
  BlobRef,
  Default,
  InstanceRef,
  PerSession,
  PerSpace,
  PerUser,
  Principal,
  Wish,
} from "@commonfabric/pattern-language";

import type { Color } from "./colors.ts";
import type { Meets, Side } from "./geometry.ts";
import type { LinePage } from "./given-state.ts";
import type { ProfileView } from "./people.ts";

/** One line: a person, a job, or anything else that runs through a year. */
export interface Line {
  number: number;
  name: string;
  color: Color;
  /** The track a new stop goes on. */
  level: number;
  /** It was running before its first stop here. */
  earlier: boolean;
  /** Its last stop is a terminus. */
  ended: boolean;
}

/**
 * A line another person now keeps too. The map shows it as it is there. Until
 * then its name is only a name. From then on it belongs to `person`.
 */
export interface Gift {
  line: number;
  person?: Principal;
  page: InstanceRef<LinePage>;
}

/** A line whose page is being made. */
export interface Giving {
  line: number;
  person: Principal;
}

export interface Photo {
  stop: Stop;
  file: BlobRef;
}

export interface Stop {
  line: number;
  date: string;
  name: string;
  note: string;
  level: number;
  side: Side;
  /**
   * The line it meets here, and on which side of this stop that line runs. Only
   * the network knows this. The other line's stop does not say so.
   */
  shared?: number;
  meets: Meets;
  /** What to say about the closed track before it. */
  closed?: string;
  picture?: "clio";
}

/** A stop of another line that says it meets a removed stop. */
export type Partner = { stop: Stop; meets: Meets };

/** What a stop held when it was taken off the map, to put it back. */
export type RemovedStop = {
  line: number;
  date: string;
  name: string;
  note: string;
  level: number;
  side: Side;
  shared?: number;
  meets: Meets;
  closed?: string;
  picture?: "clio";
  /** The stops to join to it again. */
  partners: Partner[];
};

/** A stop read from pasted text, which goes on the map when taken. */
export interface Found {
  date: string;
  name: string;
  note: string;
  /** 0 stands for the new line. */
  line: number;
  taken: boolean;
}

export type Zoom = "year" | "season" | "month";

/** What a person is busy with besides looking. */
export type Tool = "none" | "edit" | "give";

/** What a person keeps to themself in a network, in every tab. */
export interface Personal {
  /** The stops read from pasted text. */
  found: PerUser<Default<Found[], []>>;
  pasted: PerUser<Default<string, "">>;
  unread: PerUser<Default<string, "">>;
  removed?: PerUser<RemovedStop>;
  /**
   * The photo of the removed stop. A stored file can be copied to a field of
   * its own, but the runtime refuses it as a part of `removed`.
   */
  removedPhoto?: PerUser<BlobRef>;
}

/**
 * What one browser tab is looking at.
 *
 * A handler that writes one of these for a later handler has to take the value
 * from its event and write it before it reads any row of the network. A value
 * written after such a read is on the page, but the browser does not send it
 * with the next event. What cannot be written that way is in `Personal`.
 */
export interface Session {
  /** 0 when no line is chosen. */
  chosen: PerSession<Default<number, 0>>;
  open?: PerSession<Stop>;
  zoom: PerSession<Default<Zoom, "year">>;
  /** The first month in view, counted from January of the first year. */
  month: PerSession<Default<number, 0>>;
  /** Whether the open stop is being dragged. */
  lifted: PerSession<Default<boolean, false>>;

  // The browser can show a stored field before the server answers, but nothing
  // computed from one. The handlers that change the view run in the browser, so
  // they store the styles that follow from it: `lights()`, `viewOf()`,
  // `ringStyle()` and `columnsStyle()`.
  look: PerSession<Default<string, "">>;
  view: PerSession<Default<string, "">>;
  ring: PerSession<Default<string, "display:none">>;
  columns: PerSession<Default<string, "display:none">>;
  tool: PerSession<Default<Tool, "none">>;
  newLine: PerSession<Default<string, "">>;
  newName: PerSession<Default<string, "">>;
  newDate: PerSession<Default<string, "">>;
  /** What the person gets who is given the chosen line. */
  letter: PerSession<Default<string, "">>;
  recipient?: PerSession<Principal>;
}

/** The addresses an installation supplies, and what the viewer's home does. */
export interface Sources {
  /** The profile of whoever looks at the map. */
  profile?: Wish<InstanceRef<ProfileView>, "home", "profile">;
  /** An empty given line. A line becomes a gift by copying it. */
  lineRoot: Default<string, "">;
  /** An empty network, for a person who starts from a line they were given. */
  networkRoot: Default<string, "">;
}

/**
 * A network as its view and handlers see it. Each entry gives `owner`, `lines`,
 * `stops`, `free` and `started` the values its own first visit shows.
 */
export interface State extends Personal, Session, Sources {
  /** What to call an owner of the map who has no profile, or "". */
  owner: PerSpace<string>;
  year: PerSpace<Default<number, 2026>>;
  lines: PerSpace<Line[]>;
  stops: PerSpace<Stop[]>;
  photos: PerSpace<Default<Photo[], []>>;
  gifts: PerSpace<Default<Gift[], []>>;
  /**
   * The lines whose pages are being made, one for each person who gets one. The
   * space control reports a new page in a session of its own, maybe after a
   * reload, and names the person but not the line.
   */
  giving: PerSpace<Default<Giving[], []>>;
  /** The number of the next new line. */
  free: PerSpace<number>;
  /** The text of a line to begin with. */
  start: Default<string, "">;
  started: PerSpace<boolean>;
}
