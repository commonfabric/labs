/**
 * Styles of the laundry board. The week is a set of clotheslines, a booking is
 * something hung on one of them, and yellow marks what belongs to the viewer.
 *
 * The colors: ink #12333a, faint #456469, wall #cfe4dc, line #a9c9bf, recess
 * #e6f1ed, yellow #ffcf33. They are written out because a view can only use a
 * constant that is one literal, and a style can only use a variable that the
 * same element defines. Choosing between two constants needs their type to be
 * declared as string.
 */

export const page: string =
  "box-sizing:border-box;min-height:100vh;padding:22px 16px 48px;background-color:#cfe4dc;color:#12333a;font-family:Futura,Avenir Next,Century Gothic,Trebuchet MS,sans-serif;font-size:15px;line-height:1.3";

export const header: string =
  "max-width:1280px;margin:0 auto 16px;display:flex;flex-wrap:wrap;gap:8px 24px;align-items:flex-end;justify-content:space-between";

export const title: string =
  "margin:0;font-size:42px;line-height:1;font-weight:700;letter-spacing:-0.5px";

export const subtitle: string = "margin:6px 0 0;font-size:16px;color:#456469";

export const who: string =
  "display:flex;gap:10px;align-items:center;font-size:16px";

export const change: string =
  "font-family:inherit;font-size:15px;color:#12333a;background-color:transparent;border:0;text-decoration:underline;padding:12px 4px;cursor:pointer;white-space:nowrap;flex:none";

/** An enamel door plate. */
export const plate: string =
  "display:inline-block;flex:none;box-sizing:border-box;width:32px;height:32px;line-height:28px;text-align:center;border:2px solid #12333a;border-radius:7px;background-color:white;color:#12333a;font-size:15px;font-weight:700";

export const ownPlate: string =
  "display:inline-block;flex:none;box-sizing:border-box;width:32px;height:32px;line-height:28px;text-align:center;border:2px solid #12333a;border-radius:7px;background-color:#12333a;color:#ffcf33;font-size:15px;font-weight:700";

/** The initial of a person who has a picture, and the picture on top of it. */
export const portrait: string =
  "position:relative;display:inline-block;flex:none;width:36px;height:36px;line-height:36px;border-radius:50%;overflow:hidden;text-align:center;font-weight:700;background-color:white";

export const photo: string =
  "position:absolute;left:0;top:0;width:36px;height:36px;object-fit:cover";

/** Something that waits for an answer, from the viewer or from a neighbor. */
export const notice: string =
  "max-width:1280px;margin:0 auto 16px;box-sizing:border-box;display:flex;flex-wrap:wrap;gap:8px 12px;align-items:center;background-color:#fff3c4;border-radius:16px;padding:14px 16px";

export const noticeText: string =
  "margin:0;flex:1 1 240px;min-width:0;font-size:16px";

export const cards: string =
  "max-width:1280px;margin:0 auto 16px;display:grid;gap:14px;grid-template-columns:repeat(auto-fit, minmax(290px, 1fr))";

export const machine: string =
  "display:flex;gap:16px;align-items:center;background-color:white;border-radius:16px;padding:16px;box-sizing:border-box;min-width:0";

export const casing: string =
  "position:relative;flex:none;width:112px;height:136px;line-height:0";

export const drum: string =
  "position:absolute;left:21px;top:45px;width:70px;height:70px;box-sizing:border-box;overflow:hidden;border:5px solid #12333a;border-radius:50%;background-color:#e6f1ed";

export const noClothes: string =
  "position:absolute;left:0;top:0;opacity:0;transition:opacity 700ms ease-in";

export const clothes: string =
  "position:absolute;left:0;top:0;opacity:1;transition:opacity 300ms ease-out";

/** The water rises when laundry goes in and drains when it comes out. */
export const water: string =
  "position:absolute;left:0;top:26px;transition:top 900ms ease-in-out;opacity:0.82";

export const drained: string =
  "position:absolute;left:0;top:64px;transition:top 900ms ease-in-out;opacity:0.82";

export const lampOn: string =
  "position:absolute;left:88px;top:15px;width:10px;height:10px;border-radius:50%;background-color:#e2552d;transition:background-color 400ms";

export const lampOff: string =
  "position:absolute;left:88px;top:15px;width:10px;height:10px;border-radius:50%;background-color:#a9c9bf;transition:background-color 400ms";

export const machineText: string =
  "min-width:0;flex:1 1 auto;display:grid;gap:4px;justify-items:start";

export const machineName: string = "margin:0;font-size:15px;font-weight:500";

export const machineState: string =
  "margin:0;font-size:22px;line-height:1.15;font-weight:700";

export const queue: string = "margin:0 0 6px;font-size:14px;color:#456469";

export const action: string =
  "font-family:inherit;font-size:15px;font-weight:700;color:#12333a;background-color:#ffcf33;border:0;border-radius:9px;min-height:44px;padding:0 16px;cursor:pointer";

export const quiet: string =
  "font-family:inherit;font-size:15px;font-weight:500;color:#12333a;background-color:white;border:2px solid #a9c9bf;border-radius:9px;min-height:44px;padding:0 13px;cursor:pointer";

export const actions: string = "display:flex;flex-wrap:wrap;gap:8px";

export const ownCards: string =
  "max-width:1280px;margin:0 auto 16px;display:grid;gap:10px";

export const ownText: string = "flex:1 1 240px;min-width:0";

export const ownCard: string =
  "display:flex;flex-wrap:wrap;gap:10px 20px;align-items:center;background-color:white;border-radius:16px;padding:14px 16px;box-sizing:border-box;border-left:10px solid #ffcf33;min-width:0;transition:background-color 200ms";

export const heldCard: string =
  "display:flex;flex-wrap:wrap;gap:10px 20px;align-items:center;background-color:#fff3c4;border-radius:16px;padding:14px 16px;box-sizing:border-box;border-left:10px solid #ffcf33;min-width:0;transition:background-color 200ms";

export const ownLabel: string = "margin:0;font-size:15px;font-weight:500";

export const ownWhen: string =
  "margin:0;font-size:22px;line-height:1.15;font-weight:700";

export const ownDetail: string = "margin:3px 0 0;font-size:14px;color:#456469";

export const bells: string =
  "max-width:1280px;margin:0 auto 16px;box-sizing:border-box;background-color:white;border-radius:16px;padding:18px 16px";

export const bellsTitle: string =
  "margin:0 0 12px;font-size:22px;font-weight:700";

export const bellsNote: string =
  "margin:-6px 0 14px;max-width:640px;font-size:15px;color:#456469";

export const bellGrid: string =
  "display:grid;gap:8px;grid-template-columns:repeat(auto-fill, minmax(132px, 1fr))";

export const bell: string =
  "font-family:inherit;font-size:16px;font-weight:500;color:#12333a;display:flex;gap:10px;align-items:center;min-height:48px;padding:0 8px;border:2px solid #a9c9bf;border-radius:10px;background-color:white;cursor:pointer;text-align:left";

export const week: string =
  "max-width:1280px;margin:0 auto 16px;background-color:white;border-radius:16px;overflow:hidden;display:grid;gap:0;grid-template-columns:repeat(auto-fit, minmax(126px, 1fr))";

export const dayColumn: string = "padding-bottom:12px;min-width:0";

export const todayColumn: string =
  "padding-bottom:12px;min-width:0;background-color:#e6f1ed";

export const dayName: string =
  "margin:0;padding:12px 8px 8px;font-size:17px;line-height:1.15;font-weight:700;white-space:nowrap;letter-spacing:-0.2px";

export const todayName: string =
  "margin:0;padding:12px 8px 8px;font-size:17px;line-height:1.15;font-weight:700;white-space:nowrap;letter-spacing:-0.2px;background-color:#12333a;color:white";

export const dayDate: string =
  "display:block;font-size:13px;font-weight:500;opacity:0.8";

export const partName: string =
  "margin:0;padding:10px 8px 5px;font-size:13px;font-weight:500;white-space:nowrap;color:#456469";

/** The names of the machines above the two halves of a day. */
export const lanes: string =
  "display:grid;gap:6px;grid-template-columns:1fr 1fr;padding:8px 7px 0;font-size:12px;font-weight:500;text-align:center;white-space:nowrap;color:#456469";

/** One stretch of clothesline. It joins the next day's without a gap. */
export const clothesline: string =
  "border-top:2px solid #12333a;display:grid;gap:6px;grid-template-columns:1fr 1fr;padding:0 7px";

/** Everybody hangs up their own color of laundry. Examples are pale. */
export function cloth(flat: number, viewer: number, example: boolean): string {
  const color = flat === viewer
    ? "#ffcf33"
    : (example
      ? ["#fbf4e2", "#e8f2f8", "#faeae4", "#e9f2e1", "#f1edf7"]
      : ["#f7e3b5", "#bfdcee", "#f3c3b3", "#c3dcae", "#d8cdea"]).at(flat % 5) ??
      "#ffffff";
  return `position:relative;box-sizing:border-box;min-width:0;height:62px;padding:11px 3px 0;text-align:center;border-radius:0 0 9px 9px;border-bottom:5px solid #12333a26;background-color:${color};color:${
    example ? "#456469" : "#12333a"
  }`;
}

export const flatNumber: string =
  "display:block;font-size:18px;line-height:1.1;font-weight:700";

export const flatName: string =
  "display:block;font-size:13px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap";

export const leftPeg: string =
  "position:absolute;left:9px;top:-7px;width:5px;height:14px;border-radius:2px;background-color:#c08a4e";

export const rightPeg: string =
  "position:absolute;right:9px;top:-7px;width:5px;height:14px;border-radius:2px;background-color:#c08a4e";

export const free: string =
  "padding:0;white-space:nowrap;font-family:inherit;font-size:13px;font-weight:500;color:#456469;box-sizing:border-box;min-width:0;width:100%;height:62px;border:2px dashed #a9c9bf;border-top:0;border-radius:0 0 9px 9px;background-color:transparent;cursor:pointer;transition:background-color 200ms";

/** A free place while the viewer is moving a booking. */
export const target: string =
  "padding:0;white-space:nowrap;font-family:inherit;font-size:13px;font-weight:700;color:#12333a;box-sizing:border-box;min-width:0;width:100%;height:62px;border:2px dashed #12333a;border-top:0;border-radius:0 0 9px 9px;background-color:#fff3c4;cursor:pointer;transition:background-color 200ms";

/** Holds the words that show at once after a press, until the server answers. */
export const waiting: string =
  "position:sticky;bottom:18px;z-index:2;height:0;display:flex;align-items:flex-end;justify-content:center";

/** An empty line has no height, so nothing shows until there are words. */
export const waitingText: string =
  "width:300px;max-width:90vw;font-size:18px;line-height:46px;font-weight:700;text-align:center;color:#ffffff;background-color:#12333a;border-radius:23px";

export const neighbors: string =
  "max-width:1280px;margin:0 auto;display:grid;gap:12px;grid-template-columns:repeat(auto-fill, minmax(260px, 1fr))";

export const neighbor: string =
  "display:flex;gap:10px;align-items:center;min-width:0";

export const exampleBox: string =
  "max-width:1280px;margin:22px auto 0;display:flex;flex-wrap:wrap;gap:10px 20px;align-items:center";

export const exampleText: string =
  "margin:0;flex:1 1 320px;max-width:640px;font-size:14px;color:#456469";

export const doneBy: string =
  "display:block;font-size:11px;line-height:1.1;font-weight:700;color:#12333a";

export const ownerLine: string = "max-width:1280px;margin:0 auto 16px";

export const dryerDrum: string =
  "position:absolute;left:21px;top:45px;width:70px;height:70px;box-sizing:border-box;overflow:hidden;border:5px solid #12333a;border-radius:50%;background-color:#2b5159";

/** The light in the drum comes on slowly, like the heat. */
export const glow: string =
  "position:absolute;left:0;top:0;width:60px;height:60px;background-color:#ec8a3c;opacity:1;transition:opacity 1200ms ease-in";

export const noGlow: string =
  "position:absolute;left:0;top:0;width:60px;height:60px;background-color:#ec8a3c;opacity:0;transition:opacity 500ms ease-out";
