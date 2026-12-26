/** The pictures on the buttons. Mika cannot read yet. */

import { INK as C, inOval, type Pen, type Point } from "./pen.mts";

// Each one fits a single layer.
export const icons = {
  pencil(p: Pen) {
    p.fill(
      (x, y) => {
        const u = (x + y) / 2, v = x - y;
        return u > 0 && Math.abs(v - 5) < 23 && x + y > 120 && x + y < 320;
      },
      [30, 30, 180, 180],
      C.yellow,
      6,
      1.05,
      1,
    );
    p.line([[150, 170], [48, 72]], C.black, 1.5);
    p.line([[176, 144], [74, 46]], C.black, 1.5);
    p.line([[48, 72], [30, 28], [74, 46]], C.black, 1.5);
    p.line([[36, 36], [44, 44]], C.black, 4);
    p.line([[150, 170], [166, 178], [184, 160], [176, 144]], C.pink, 5);
    p.line([[48, 72], [74, 46]], C.black, 1);
  },
  open(p: Pen) {
    p.fill(
      (x, y) => x > 60 && x < 150 && y > 26 && y < 172,
      [60, 26, 150, 172],
      C.sky,
      8,
      1.15,
      0.1,
    );
    p.line([[54, 178], [54, 22], [156, 22], [156, 178]], C.brown, 3);
    p.line([[54, 22], [16, 42], [16, 192], [54, 176]], C.brown, 3);
    p.dot(28, 118, C.yellow, 6);
    p.oval(104, 74, 17, 17, C.yellow, 5);
    p.line([[62, 160], [92, 146], [120, 158], [148, 146]], C.green, 5);
  },
  closed(p: Pen) {
    p.fill(
      (x, y) => x > 48 && x < 152 && y > 26 && y < 174,
      [48, 26, 152, 174],
      C.brown,
      9,
      1.15,
      0.15,
    );
    p.line([[42, 180], [42, 20], [158, 20], [158, 180], [40, 180]], C.black, 2);
    p.dot(134, 104, C.yellow, 8);
    p.line([[84, 66], [94, 72], [104, 66]], C.black, 1);
    p.line([[112, 66], [122, 72], [130, 66]], C.black, 1);
  },
  shelf(p: Pen) {
    p.line([[14, 164], [186, 160]], C.brown, 6);
    p.line([[36, 172], [36, 190]], C.brown, 3);
    p.line([[164, 170], [164, 188]], C.brown, 3);
    p.line([[100, 18], [100, 112]], C.green, 7);
    p.line([[62, 82], [100, 124], [138, 82]], C.green, 7);
  },
  undo(p: Pen) {
    const pts: Point[] = [];
    for (let a = -2.6; a < 1.9; a += 0.2) {
      pts.push([106 + Math.cos(a) * 58, 112 + Math.sin(a) * 54]);
    }
    p.line(pts, C.blue, 6);
    p.line([[92, 66], [44, 84], [44, 34]], C.blue, 6);
  },
  crumple(p: Pen) {
    p.oval(100, 108, 62, 58, C.grey, 3, 0, 6.6, 6);
    p.line([[58, 84], [92, 104], [82, 138]], C.grey, 2);
    p.line([[92, 104], [140, 84]], C.grey, 2);
    p.line([[110, 158], [122, 122], [152, 130]], C.grey, 2);
    p.line([[30, 30], [58, 58]], C.red, 4);
    p.line([[58, 30], [30, 58]], C.red, 4);
  },
  wave(p: Pen) {
    p.fill(inOval(100, 122, 38, 40), [62, 82, 138, 162], C.skin, 7, 1.05, 0.2);
    for (const [x, y] of [[70, 34], [92, 22], [114, 24], [134, 40]]) {
      p.line([[100 + (x - 100) * 0.7, 98], [x, y]], C.skin, 7);
    }
    p.line([[66, 124], [38, 98]], C.skin, 7);
    p.line([[164, 60], [178, 78]], C.blue, 2);
    p.line([[172, 42], [192, 66]], C.blue, 2);
    p.line([[28, 60], [18, 78]], C.blue, 2);
    p.line([[72, 172], [128, 172]], C.red, 7);
  },
  hand(p: Pen) {
    p.fill(inOval(112, 134, 40, 34), [72, 100, 152, 168], C.skin, 7, 1.05, 0.2);
    p.line([[92, 110], [86, 40]], C.skin, 8);
    p.line([[112, 104], [112, 92]], C.skin, 8);
    p.line([[134, 110], [136, 98]], C.skin, 8);
    p.line([[76, 140], [50, 118]], C.skin, 7);
    p.line([[62, 30], [56, 18]], C.blue, 2);
    p.line([[86, 20], [86, 8]], C.blue, 2);
    p.line([[110, 30], [118, 18]], C.blue, 2);
  },
  empty(p: Pen) {
    p.line([[40, 88], [44, 176], [158, 174], [158, 86], [38, 88]], C.brown, 3);
    p.line([[40, 88], [18, 62]], C.brown, 3);
    p.line([[158, 86], [184, 58]], C.brown, 3);
    p.line(
      [[70, 120], [84, 132], [98, 120], [112, 132], [126, 120]],
      C.grey,
      1,
    );
    p.line(
      [[88, 46], [90, 30], [108, 26], [114, 40], [102, 52], [101, 60]],
      C.red,
      3,
    );
    p.dot(101, 74, C.red, 4);
  },
  asleep(p: Pen) {
    p.fill(inOval(88, 134, 60, 38), [28, 96, 148, 172], C.purple, 7, 1.05, 0.2);
    p.line([[58, 122], [68, 130], [78, 122]], C.white, 1.5);
    p.line([[96, 122], [106, 130], [116, 122]], C.white, 1.5);
    p.oval(86, 148, 6, 5, C.white, 1);
    for (const [x, y, s] of [[128, 86, 14], [150, 54, 18], [172, 22, 20]]) {
      p.line(
        [[x - s, y - s / 2], [x + s / 3, y - s / 2], [x - s, y + s], [
          x + s / 3,
          y + s,
        ]],
        C.blue,
        2,
      );
    }
  },
  away(p: Pen) {
    for (const [x, y] of [[34, 164], [64, 140], [78, 98], [112, 82]]) {
      p.oval(x, y, 6, 9, C.brown, 5);
      p.dot(x - 9, y - 19, C.brown, 2);
      p.dot(x, y - 23, C.brown, 2);
      p.dot(x + 10, y - 18, C.brown, 2);
    }
    p.line([[150, 14], [150, 92], [190, 92], [190, 14], [150, 14]], C.green, 3);
    p.dot(160, 56, C.yellow, 4);
    p.line([[134, 40], [124, 34]], C.grey, 2);
    p.line([[134, 58], [120, 58]], C.grey, 2);
  },
  bites(p: Pen) {
    p.oval(100, 100, 74, 58, C.red, 6);
    for (let i = 0; i < 5; i++) {
      const x = 52 + i * 24;
      p.line(
        [[x - 10, 62 + Math.abs(i - 2) * 6], [x, 90 + Math.abs(i - 2) * 2], [
          x + 10,
          62 + Math.abs(i - 2) * 6,
        ]],
        C.black,
        1.5,
      );
      p.line(
        [[x - 10, 140 - Math.abs(i - 2) * 6], [x, 112 - Math.abs(i - 2) * 2], [
          x + 10,
          140 - Math.abs(i - 2) * 6,
        ]],
        C.black,
        1.5,
      );
    }
  },
  melts(p: Pen) {
    p.line([[34, 76], [60, 44], [110, 34], [156, 50], [170, 82]], C.pink, 8);
    p.fill(
      (x, y) => y > 54 && y < 100 && x > 38 && x < 166,
      [38, 54, 166, 100],
      C.pink,
      7,
      1,
      0.05,
    );
    p.line([[48, 98], [48, 134]], C.pink, 7);
    p.line([[84, 100], [84, 160]], C.pink, 7);
    p.line([[122, 98], [122, 124]], C.pink, 7);
    p.line([[156, 96], [156, 146]], C.pink, 7);
    p.line([[30, 182], [80, 178], [170, 184]], C.pink, 6);
    p.dot(78, 72, C.black, 3);
    p.dot(122, 72, C.black, 3);
    p.line([[90, 92], [100, 86], [112, 92]], C.black, 1.5);
  },
  loud(p: Pen) {
    p.fill(
      (x, y) => x > 24 && x < 92 && Math.abs(y - 100) < 14 + (x - 24) * 0.6,
      [24, 40, 92, 160],
      C.orange,
      7,
      1.05,
      0.2,
    );
    p.line([[24, 84], [24, 118], [92, 158], [92, 42], [24, 84]], C.black, 1.5);
    for (const r of [28, 52, 76]) {
      const pts: Point[] = [];
      for (let a = -0.75; a < 0.8; a += 0.15) {
        pts.push([100 + Math.cos(a) * r, 100 + Math.sin(a) * r]);
      }
      p.line(pts, C.blue, 3);
    }
  },
  key(p: Pen) {
    p.oval(56, 72, 30, 30, C.yellow, 6);
    p.line([[80, 94], [162, 172]], C.yellow, 6);
    p.line([[136, 148], [156, 128]], C.yellow, 6);
    p.line([[156, 166], [176, 146]], C.yellow, 6);
  },
  shop(p: Pen) {
    p.fill(
      (x, y) => x > 30 && x < 170 && y > 84 && y < 176,
      [30, 84, 170, 176],
      C.orange,
      8,
      1.15,
      0.1,
    );
    p.line([[28, 80], [30, 180], [170, 178], [172, 80]], C.brown, 3);
    [C.red, C.white, C.red, C.white, C.red].forEach((ink, i) =>
      p.line([[32 + i * 34, 34], [32 + i * 34, 78]], ink, 13)
    );
    p.line([[16, 20], [184, 20]], C.brown, 3);
    p.line([[84, 178], [84, 116], [120, 116], [120, 178]], C.brown, 3);
  },
  /** Somebody whom Mika has not drawn yet. */
  stranger(p: Pen) {
    p.oval(92, 96, 58, 66, C.grey, 2);
    p.dot(72, 88, C.grey, 4);
    p.dot(110, 88, C.grey, 4);
    p.line([[74, 124], [92, 131], [110, 124]], C.grey, 1.5);
    p.line([[186, 186], [140, 140]], C.yellow, 9);
    p.line([[128, 128], [118, 118]], C.black, 3);
  },
  /** The tray, with an arrow down into it. */
  tray(p: Pen) {
    p.line([[30, 120], [36, 168], [164, 168], [170, 120]], C.brown, 4);
    p.line([[100, 26], [100, 132]], C.green, 4);
    p.line([[72, 104], [100, 134], [128, 104]], C.green, 4);
  },
  heart(p: Pen) {
    p.fill(
      (x, y) =>
        inOval(68, 74, 38, 36)(x, y) || inOval(132, 74, 38, 36)(x, y) ||
        (y >= 74 && y < 176 && Math.abs(x - 100) < 70 - (y - 74) * 0.68),
      [28, 36, 172, 176],
      C.red,
      9,
      1.1,
      0.3,
    );
  },
};
