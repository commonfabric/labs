/** Fills an album as two people. `mockFile()` stands for a chosen file. */

import {
  button,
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
    ben.presses(button("Open Soup after the rain")),
    ben.fills(field("Your story"), "It was the best soup ever."),
    ben.presses(button("Save your story")),
    // A second story of the same person replaces the first.
    ada.lacks(field("Your story")),
    ada.presses(button("Change")),
    ada.fills(field("Your story"), "The pot fell over once."),
    ada.presses(button("Save your story")),
    ben.sees(album.stories, [
      { text: "The pot fell over once." },
      { text: "It was the best soup ever." },
    ]),
  ];
});

export const photos = test("adds the pictures among the files", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const album = PhotoMemories({});
  return [
    ada.sends(album.join, { name: "Ada" }),
    ada.presses(button("Open Fog on the first morning")),
    ada.sends(album.addPhotos, {
      files: [
        { name: "boat.png", file: mockFile("image/png", "boat") },
        { name: "list.txt", file: mockFile("text/plain", "bread") },
        { name: "cake.jpg", file: mockFile("image/jpeg", "cake") },
      ],
    }),
    ben.sees(album.photos, [
      { name: "boat.png", file: mockFile("image/png", "boat") },
      { name: "cake.jpg", file: mockFile("image/jpeg", "cake") },
    ]),
    ada.sends(album.addPhotos, {
      files: [{ name: "list.txt", file: mockFile("text/plain", "bread") }],
    }).refused("handler"),
  ];
});

export const ownPhotos = test("lets nobody remove another's photo", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const album = PhotoMemories({});
  return [
    ada.sends(album.join, { name: "Ada" }),
    ada.presses(button("Open Fog on the first morning")),
    ada.sends(album.addPhotos, {
      files: [{ name: "fog.png", file: mockFile("image/png", "fog") }],
    }),
    ada.lacks(button("Remove this moment")),
    ben.presses(button("Open Fog on the first morning")),
    ben.lacks(button("Remove fog.png")),
    ben.sends(album.removePhoto, ({ read }) => ({
      photo: read(album.photos)[0],
    })).refused("handler"),
    ada.presses(button("Remove fog.png")),
    ada.presses(button("Remove this moment")),
    ben.sees(album.moments, (moments) => moments.length === 2),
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
    cleo.sends(album.addMoment, { title: "Rain" }).refused("role"),
  ];
});
