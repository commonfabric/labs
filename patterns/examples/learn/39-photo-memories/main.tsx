/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * An album that several people fill. A moment has the photos of everybody who
 * was there, and each person tells it in their own words.
 *
 * New here: files. A control lets a person choose photos, the space stores
 * them, and a row keeps a reference that an image or a download shows.
 */

import {
  pattern,
  type PatternState,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

import { Join, join } from "../join.tsx";
import { nameOf } from "../people.ts";
import {
  addMoment,
  addPhotos,
  clearDraft,
  close,
  look,
  type Moment,
  type Photo,
  removeMoment,
  removePhoto,
  type State,
  type Story,
  tell,
  turn,
  typeStory,
} from "./album.ts";
import { Drawing } from "./scene.tsx";

const QUIET = "margin:0;color:var(--cf-theme-color-text-muted)";
const ROW = "display:flex;flex-wrap:wrap;gap:0.6rem;align-items:center";
const GRID =
  "display:grid;gap:1.25rem;grid-template-columns:repeat(auto-fill,minmax(15rem,1fr))";
const PHOTOS =
  "display:grid;gap:1.25rem;align-items:start;grid-template-columns:repeat(auto-fill,minmax(17rem,1fr))";
const PRINT =
  "display:grid;gap:0.6rem;width:100%;padding:0.7rem 0.7rem 0.9rem;text-align:left;color:inherit;border:1px solid var(--cf-theme-color-border);border-radius:4px;background-color:var(--cf-theme-color-surface);box-shadow:0 2px 8px rgba(0,0,0,0.12)";

/** A form submits only with a native button. */
const SUBMIT =
  "justify-self:start;min-height:2.125rem;padding:0 0.75rem;border:0;border-radius:var(--cf-theme-border-radius);background-color:var(--cf-theme-color-primary);color:var(--cf-theme-color-primary-foreground);font-family:inherit;font-size:0.8125rem";

function counted(count: number, one: string, many: string): string {
  return `${count} ${count === 1 ? one : many}`;
}

function addStyle(shown: boolean): string {
  return shown ? "display:grid;gap:0.4rem" : "display:none";
}

/** The first photo of a moment, or a drawing, and who has told about it. */
const Cover = pattern(
  (s: PatternState<{ moment: Moment; photos: Photo[]; stories: Story[] }>) => {
    const photo = s.photos.find((p) => p.moment === s.moment);
    return {
      [UI]: (
        <div style="display:grid;gap:0.6rem">
          <div style="display:flex;aspect-ratio:4/3;overflow:hidden">
            {photo === undefined ? <Drawing scene={s.moment.scene} /> : (
              <img
                src={photo.file}
                alt=""
                style="width:100%;height:100%;object-fit:cover"
              />
            )}
          </div>
          <strong>{s.moment.title}</strong>
          <div style="display:flex;justify-content:space-between;min-height:1.5rem">
            <span style={QUIET}>{s.moment.when ?? ""}</span>
            <div style="display:flex;gap:0.25rem">
              {s.stories.filter((t) => t.moment === s.moment).map((t) => (
                <cf-avatar size="sm" name={nameOf(t.by)} />
              ))}
            </div>
          </div>
        </div>
      ),
    };
  },
);

export default pattern((s: PatternState<State>, { viewer }) => {
  const me = s.people.find((p) => p.principal === viewer);
  // Looked up again, so that the page closes a moment that somebody removed.
  const open = s.moments.find((m) => m === s.open);
  const photos = s.photos.filter((p) => p.moment === s.open);
  const told = s.stories.filter((t) => t.moment === s.open);
  const mine = told.find((t) => t.by.principal === viewer);
  const draft = s.draftFor === s.open ? s.draft : undefined;
  const writing = mine === undefined || draft !== undefined;
  const text = draft ?? "";

  const show = look(s);
  const go = turn(s);
  const keep = tell(s);
  const addHere = addPhotos(s);
  const dropPhoto = removePhoto(s);
  const dropMoment = removeMoment(s);

  return {
    name: s.name,
    moments: s.moments,
    photos: s.photos,
    stories: s.stories,
    join: join(s),
    addMoment: addMoment(s),
    addPhotos: addHere,
    removePhoto: dropPhoto,
    removeMoment: dropMoment,
    [TITLE]: s.name,
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#2f6673", dark: "#8ecbd8" } }}>
        <div style="display:grid;gap:1.25rem;box-sizing:border-box;width:100%;max-width:62rem;margin:0 auto;padding:1.25rem 1rem 3rem">
          <header style="display:flex;flex-wrap:wrap;gap:0.75rem;align-items:center;justify-content:space-between">
            <div>
              <h1 style="margin:0;font-size:1.6rem">{s.name}</h1>
              <p style={QUIET}>
                {counted(s.photos.length, "photo", "photos")},{" "}
                {counted(s.stories.length, "story", "stories")}
              </p>
            </div>
          </header>

          <Join
            why="Join to add photos and stories. The others see your name beside them."
            people={s.people}
            profile={s.profile}
            join={join(s)}
          />

          {s.draft !== undefined && s.draftFor !== undefined &&
            s.draftFor !== s.open && (
            <p role="status" aria-label="Not saved yet" style={QUIET}>
              Your story about “{s.draftFor.title}” is not saved yet.
            </p>
          )}

          {open === undefined && (
            <section aria-label="Moments" style={GRID}>
              {s.moments.map((moment) => (
                <button
                  type="button"
                  aria-label={`Open ${moment.title}`}
                  onClick={() => show({ moment })}
                  style={`cursor:pointer;${PRINT}`}
                >
                  <Cover
                    moment={moment}
                    photos={s.photos}
                    stories={s.stories}
                  />
                </button>
              ))}
            </section>
          )}
          {open === undefined && me !== undefined && (
            <cf-message-input
              aria-label="New moment"
              placeholder="What else happened?"
              buttonText="Add a moment"
              oncf-send={(e) => addMoment(s)({ title: e.message })}
            />
          )}

          {open !== undefined && (
            <section aria-label={open.title} style="display:grid;gap:1.25rem">
              <div style={ROW}>
                <cf-button variant="ghost" onClick={close(s)}>
                  All moments
                </cf-button>
                <cf-button
                  variant="ghost"
                  onClick={() =>
                    go({ by: -1 })}
                >
                  Previous
                </cf-button>
                <cf-button
                  variant="ghost"
                  onClick={() =>
                    go({ by: 1 })}
                >
                  Next
                </cf-button>
              </div>
              <div>
                <h2 style="margin:0;font-size:1.35rem">{open.title}</h2>
                <p style={QUIET}>{open.when ?? ""}</p>
              </div>

              {photos.length === 0 && (
                <div style="display:flex;max-width:34rem;aspect-ratio:4/3;overflow:hidden;border-radius:4px">
                  <Drawing scene={open.scene} />
                </div>
              )}
              <div style={PHOTOS}>
                {photos.map((photo) => {
                  // A button takes only a label that everybody here may read.
                  // So the label comes before the names, which can be private.
                  const label = `Remove ${photo.name}`;
                  return (
                    <article style={PRINT}>
                      {/* `src` takes the reference, and never an address. */}
                      <img
                        src={photo.file}
                        alt={`${photo.moment.title}, photo by ${
                          nameOf(photo.by)
                        }`}
                        style="width:100%;height:auto"
                      />
                      <div style={ROW}>
                        <cf-avatar size="sm" name={nameOf(photo.by)} />
                        <span>{nameOf(photo.by)}</span>
                      </div>
                      <div style={ROW}>
                        {/* With `src`, the same control offers a download. */}
                        <cf-file src={photo.file} name={photo.name} />
                        {/* Closed, so that a double click removes one photo. */}
                        {photo.by.principal === viewer && (
                          <details>
                            <summary style={QUIET}>More</summary>
                            <cf-button
                              size="sm"
                              variant="outline"
                              aria-label={label}
                              onClick={() => dropPhoto({ photo })}
                            >
                              Remove
                            </cf-button>
                          </details>
                        )}
                      </div>
                    </article>
                  );
                })}
              </div>
            </section>
          )}

          {
            /* Each moment has a control of its own, and the page shows that of
                the open one. So a press on "Next" or "All moments" during an
                upload changes neither where the photos go nor whether they
                arrive. With one control and `moment: open`, they would go to
                the moment that is open when the upload ends. */
          }
          {me !== undefined &&
            s.moments.map((moment) => (
              <div style={addStyle(moment === open)}>
                <h3 style="margin:0;font-size:1rem">Add your photos</h3>
                <cf-file
                  oncf-files={(e) => addHere({ moment, files: e.files })}
                />
              </div>
            ))}

          {open !== undefined && (
            <section aria-label="Stories" style="display:grid;gap:1.25rem">
              {told.map((t) => (
                <article style="display:flex;gap:0.75rem;align-items:flex-start">
                  <cf-avatar name={nameOf(t.by)} />
                  <div style="display:grid;gap:0.15rem">
                    <strong>{nameOf(t.by)} remembers</strong>
                    <p style="margin:0;white-space:pre-wrap">{t.text}</p>
                  </div>
                  {t.by.principal === viewer && !writing && (
                    <cf-button
                      size="sm"
                      variant="ghost"
                      onClick={() => typeStory(s)({ value: t.text })}
                    >
                      Change
                    </cf-button>
                  )}
                </article>
              ))}
              {me !== undefined && writing && (
                <form
                  role="form"
                  aria-label="Story"
                  onSubmit={clearDraft(s)}
                  style="display:grid;gap:0.6rem;max-width:34rem"
                >
                  <cf-textarea
                    aria-label="Your story"
                    placeholder="What do you remember?"
                    rows={3}
                    value={text}
                    oncf-input={(e) => typeStory(s)({ value: e.value })}
                  />
                  {/* Nothing is left to save after the first of two quick presses. */}
                  <button
                    type="submit"
                    disabled={draft === undefined}
                    style={SUBMIT}
                    onClick={() =>
                      keep({ moment: open })}
                  >
                    Save your story
                  </button>
                </form>
              )}
              {me !== undefined && photos.length === 0 && told.length === 0 && (
                <div>
                  <cf-button
                    variant="ghost"
                    onClick={() =>
                      dropMoment({ moment: open })}
                  >
                    Remove this moment
                  </cf-button>
                </div>
              )}
              {me === undefined && (
                <p style={QUIET}>Join the album to add to it.</p>
              )}
            </section>
          )}
        </div>
      </cf-theme>
    ),
  };
});
