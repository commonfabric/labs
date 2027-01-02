/** Fills an album as two people. `mockFile()` stands for a chosen file. */

import {
  button,
  control,
  field,
  mockFile,
  test,
} from "@commonfabric/pattern-language/test";

import PhotoMemories from "./main.tsx";

export const stories = test("tells one moment in the words of two", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const album = PhotoMemories({});
  return [
    ada.sends(album.join, { name: "Ada" }),
    ben.sends(album.join, { name: "Ben" }),
    ada.presses(button("Open Soup after the rain")),
    ada.fills(field("Your story"), "The pot fell over twice."),
    ada.presses(button("Save your story")),
    // A browser submits the form with the same press, and that closes it.
    ada.presses(control("form", "Story")),
    ben.presses(button("Open Soup after the rain")),
    ben.fills(field("Your story"), "It was the best soup ever."),
    ben.presses(button("Save your story")),
    ben.presses(control("form", "Story")),
    // A second story of the same person replaces the first.
    ada.lacks(field("Your story")),
    ada.presses(button("Change")),
    ada.fills(field("Your story"), "The pot fell over once."),
    ada.presses(button("Save your story")),
    ada.presses(control("form", "Story")),
    ben.sees(album.stories, [
      { text: "The pot fell over once." },
      { text: "It was the best soup ever." },
    ]),
  ];
});

export const drafts = test("keeps a story that is not saved yet", (t) => {
  const ada = t.owner("Ada");
  const album = PhotoMemories({});
  return [
    ada.sends(album.join, { name: "Ada" }),
    ada.presses(button("Open Soup after the rain")),
    ada.fills(field("Your story"), "The pot fell over twice."),
    ada.lacks(control("status", "Not saved yet")),
    ada.presses(button("All moments")),
    ada.sees(
      control("status", "Not saved yet").textContent,
      "Your story about “Soup after the rain” is not saved yet.",
    ),
    ada.presses(button("Open Fog on the first morning")),
    ada.sees(field("Your story").value, ""),
    ada.presses(button("Next")),
    ada.presses(button("Next")),
    ada.sees(field("Your story").value, "The pot fell over twice."),
    ada.presses(button("Save your story")),
    ada.sees(album.stories, [{
      text: "The pot fell over twice.",
      moment: { title: "Soup after the rain" },
    }]),
  ];
});

export const photos = test("adds the pictures among the files", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const album = PhotoMemories({});
  return [
    ben.sends(album.addMoment, { title: "Rain" }).refused("handler"),
    ada.sends(album.join, { name: "Ada" }),
    // The files of an upload can arrive when another moment is open.
    ada.presses(button("Open The long way to the viewpoint")),
    ada.sends(album.addPhotos, ({ read }) => ({
      moment: read(album.moments)[0],
      files: [
        { name: "boat.png", file: mockFile("image/png", "boat") },
        { name: "list.txt", file: mockFile("text/plain", "bread") },
        { name: "cake.jpg", file: mockFile("image/jpeg", "cake") },
      ],
    })),
    ben.sees(album.photos, [
      {
        name: "boat.png",
        file: mockFile("image/png", "boat"),
        moment: { title: "Fog on the first morning" },
      },
      { name: "cake.jpg", file: mockFile("image/jpeg", "cake") },
    ]),
    ada.sends(album.addPhotos, ({ read }) => ({
      moment: read(album.moments)[0],
      files: [{ name: "list.txt", file: mockFile("text/plain", "bread") }],
    })).refused("handler"),
  ];
});

export const ownPhotos = test("lets nobody remove another's photo", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const album = PhotoMemories({});
  return [
    ada.sends(album.join, { name: "Ada" }),
    ada.presses(button("Open Fog on the first morning")),
    ada.sends(album.addPhotos, ({ read }) => ({
      moment: read(album.moments)[0],
      files: [{ name: "fog.png", file: mockFile("image/png", "fog") }],
    })),
    ada.lacks(button("Remove this moment")),
    ben.presses(button("Open Fog on the first morning")),
    ben.lacks(button("Remove fog.png")),
    ben.sends(album.removePhoto, ({ read }) => ({
      photo: read(album.photos)[0],
    })).refused("handler"),
    ada.presses(button("Remove fog.png")),
    // Ben has not joined.
    ben.lacks(button("Remove this moment")),
    ben.sends(album.removeMoment, ({ read }) => ({
      moment: read(album.moments)[0],
    })).refused("handler"),
    ada.presses(button("Remove this moment")),
    ben.sees(album.moments, (moments) => moments.length === 2),
  ];
});

export const keeps = test("keeps a moment that somebody added to", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const album = PhotoMemories({});
  return [
    ada.sends(album.join, { name: "Ada" }),
    ben.sends(album.join, { name: "Ben" }),
    ada.presses(button("Open Fog on the first morning")),
    ada.fills(field("Your story"), "We saw nothing at all."),
    ada.presses(button("Save your story")),
    ada.presses(control("form", "Story")),
    ben.sends(album.removeMoment, ({ read }) => ({
      moment: read(album.moments)[0],
    })).refused("handler"),
    // Saving an empty text takes the story back.
    ada.presses(button("Change")),
    ada.fills(field("Your story"), ""),
    ada.presses(button("Save your story")),
    ada.presses(control("form", "Story")),
    ben.sees(album.stories, []),
    ada.sends(album.addPhotos, ({ read }) => ({
      moment: read(album.moments)[0],
      files: [{ name: "fog.png", file: mockFile("image/png", "fog") }],
    })),
    ben.sends(album.removeMoment, ({ read }) => ({
      moment: read(album.moments)[0],
    })).refused("handler"),
  ];
});

export const gone = test("closes a moment that somebody removed", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const album = PhotoMemories({});
  return [
    ada.sends(album.join, { name: "Ada" }),
    ben.presses(button("Open Fog on the first morning")),
    ada.presses(button("Open Fog on the first morning")),
    ada.presses(button("Remove this moment")),
    ben.lacks(button("Next")),
    ben.presses(button("Open Soup after the rain")),
  ];
});

export const readers = test("lets a reader look and not write", (t) => {
  const ada = t.owner("Ada");
  const cleo = t.reader("Cleo");
  const album = PhotoMemories({});
  return [
    ada.sends(album.join, { name: "Ada" }),
    cleo.presses(button("Open Fog on the first morning")),
    cleo.lacks(button("Save your story")),
    cleo.presses(button("Next")),
    cleo.presses(button("All moments")),
    cleo.sends(album.join, { name: "Cleo" }).refused("role"),
  ];
});
