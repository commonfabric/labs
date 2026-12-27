/** The nine things in the box when the shop opens for the first time. */

import { INK as C, inOval, type Pen, type Point, type Shape } from "./pen.mts";

export const things = {
  puddle(p: Pen) {
    const inP: Shape = (x, y) =>
      inOval(100, 128, 78, 34)(x, y) || inOval(60, 112, 34, 22)(x, y) ||
      inOval(150, 116, 30, 20)(x, y);
    p.fill(inP, [15, 85, 186, 168], C.sky, 4, 1.02, 0.12);
    const pts: Point[] = [];
    for (let a = 0; a <= 6.5; a += 0.16) {
      let r = 20;
      while (r < 130 && inP(100 + Math.cos(a) * r, 126 + Math.sin(a) * r)) {
        r += 2;
      }
      pts.push([100 + Math.cos(a) * r, 126 + Math.sin(a) * r]);
    }
    p.line(pts, C.blue, 0.5);
    p.oval(120, 132, 22, 8, C.blue, 0);
    p.oval(120, 132, 9, 3, C.blue, 0);
    // The paw prints of the dog that was in it.
    for (const [x, y] of [[44, 60], [66, 42], [92, 34]]) {
      p.dot(x, y, C.brown, 4);
      p.dot(x - 8, y - 9, C.brown, 1);
      p.dot(x, y - 13, C.brown, 1);
      p.dot(x + 8, y - 9, C.brown, 1);
    }
    p.line([[160, 60], [157, 74]], C.blue, 0);
    p.line([[176, 48], [172, 64]], C.blue, 0);
    p.line([[146, 44], [143, 56]], C.blue, 0);
  },
  wind(p: Pen) {
    p.fill(
      (x, y) => x > 42 && x < 158 && y > 98 && y < 176,
      [42, 98, 158, 176],
      C.orange,
      4,
      1.05,
      0.3,
    );
    p.line([[40, 97], [44, 178], [160, 175], [157, 95], [38, 98]], C.brown, 1);
    p.line([[40, 97], [16, 78], [70, 72], [92, 95]], C.brown, 1);
    p.line([[157, 95], [186, 74], [136, 70], [108, 95]], C.brown, 1);
    const curl = (x: number, y: number, s: number, dir: number) => {
      const pts: Point[] = [];
      for (let a = 0; a < 5.4; a += 0.3) {
        pts.push([
          x + dir * (Math.cos(a) * s * (1 - a / 7)),
          y - Math.sin(a) * s * (1 - a / 7),
        ]);
      }
      return pts;
    };
    p.line([[98, 92], [84, 62], [40, 50], ...curl(38, 34, 17, 1)], C.sky, 1);
    p.line([[102, 90], [108, 50], ...curl(92, 26, 18, 1)], C.blue, 0.5);
    p.line(
      [[106, 92], [130, 60], [168, 50], ...curl(162, 32, 17, -1)],
      C.sky,
      1,
    );
    p.line(
      [[70, 130], [82, 140], [94, 128], [106, 140], [118, 128], [130, 140]],
      C.brown,
      0,
    );
  },
  shadow(p: Pen) {
    const parts: Shape[] = [
      inOval(96, 128, 56, 24),
      inOval(158, 100, 22, 18),
      (x, y) => x > 48 && x < 60 && y > 130 && y < 176,
      (x, y) => x > 72 && x < 84 && y > 136 && y < 178,
      (x, y) => x > 112 && x < 124 && y > 136 && y < 178,
      (x, y) => x > 136 && x < 148 && y > 122 && y < 176,
      (x, y) => x > 170 && x < 192 && y > 100 && y < 112,
    ];
    p.fill(
      (x, y) => parts.some((f) => f(x, y)),
      [38, 80, 194, 178],
      C.grey,
      3,
      0.95,
      0.5,
    );
    p.line([[44, 122], [26, 104], [20, 84], [28, 72]], C.grey, 3);
    p.line([[146, 88], [140, 70], [154, 84]], C.grey, 2.5);
    p.line([[164, 84], [174, 68], [174, 88]], C.grey, 2.5);
    // The dog has already left the picture.
    p.line([[8, 184], [60, 181], [120, 185], [192, 182]], C.green, 1);
    for (const x of [14, 30, 52, 98, 104, 160, 184]) {
      p.line([[x, 184], [x + 3, 174]], C.green, 0);
    }
    p.oval(34, 30, 15, 14, C.yellow, 1);
    p.fill(inOval(34, 30, 13, 12), [20, 16, 48, 44], C.yellow, 3, 1);
    for (let a = 0; a < 6.2; a += 0.8) {
      p.line(
        [[34 + Math.cos(a) * 21, 30 + Math.sin(a) * 20], [
          34 + Math.cos(a) * 30,
          30 + Math.sin(a) * 28,
        ]],
        C.yellow,
        0.5,
      );
    }
  },
  hole(p: Pen) {
    for (let i = 0; i < 5; i++) {
      p.oval(
        100 + p.random() * 6 - 3,
        112 + p.random() * 6 - 3,
        58 - i * 11,
        40 - i * 7.6,
        C.black,
        2.5,
        i,
        i + 6.6,
        2,
      );
    }
    // One thick stroke across the middle leaves paper between the rings.
    const over = p.random() * 5;
    p.line([[46, 106.3], [128 + over, 81.6 - over * 0.3]], C.black, 4, 0.9);
    p.oval(100, 112, 64, 45, C.brown, 1);
    p.line([[160, 78], [168, 60]], C.brown, 0.5);
    p.line([[150, 66], [154, 50]], C.brown, 0.5);
    p.line([[44, 74], [34, 60]], C.brown, 0.5);
    // Somebody small looks out.
    p.dot(88, 104, C.white, 3);
    p.dot(110, 104, C.white, 3);
    p.dot(89, 105, C.black, 0);
    p.dot(111, 105, C.black, 0);
  },
  rainbow(p: Pen) {
    const bands = [C.red, C.orange, C.yellow, C.green, C.blue, C.purple];
    bands.forEach((ink, i) => {
      const r = 138 - i * 15;
      const pts: Point[] = [];
      for (let a = 3.2; a < 4.62 - i * 0.015; a += 0.09) {
        pts.push([152 + Math.cos(a) * r, 166 + Math.sin(a) * r]);
      }
      p.line(pts, ink, 4, 1.4);
    });
    p.oval(28, 170, 18, 11, C.grey, 1);
    p.oval(50, 172, 20, 12, C.grey, 1);
    p.oval(40, 162, 14, 10, C.grey, 1);
    p.line(
      [[160, 24], [154, 40], [163, 56], [154, 74], [162, 92], [156, 104]],
      C.black,
      0,
    );
  },
  moon(p: Pen) {
    p.fill(() => true, [6, 6, 194, 34], C.blue, 5, 1.15, 0.03);
    p.fill(
      inOval(100, 108, 62, 60),
      [38, 48, 162, 168],
      C.yellow,
      5,
      1.08,
      0.4,
    );
    p.oval(100, 108, 64, 62, C.orange, 1);
    // The back of the head: hair, ears and a bow.
    for (let i = 0; i < 9; i++) {
      p.line(
        [[62 + i * 9.5, 52 + Math.abs(i - 4) * 3.2], [
          58 + i * 10.5,
          74 + Math.abs(i - 4) * 2,
        ]],
        C.brown,
        1,
      );
    }
    p.oval(34, 112, 9, 13, C.orange, 1);
    p.oval(166, 112, 9, 13, C.orange, 1);
    p.line(
      [[100, 150], [78, 140], [80, 162], [100, 150], [122, 140], [120, 162], [
        100,
        150,
      ]],
      C.red,
      1.5,
    );
    for (const [x, y] of [[20, 60], [182, 54], [18, 160], [184, 168]]) {
      p.line([[x - 6, y], [x + 6, y]], C.blue, 0);
      p.line([[x, y - 6], [x, y + 6]], C.blue, 0);
    }
  },
  monster(p: Pen) {
    const body: Shape = (x, y) => inOval(82, 122, 52, 54)(x, y);
    p.fill(body, [28, 66, 136, 178], C.purple, 4, 1.05, 0.6);
    p.oval(82, 122, 55, 57, C.purple, 1);
    p.line([[52, 72], [44, 46], [62, 64]], C.purple, 1.5);
    p.line([[104, 68], [116, 42], [118, 74]], C.purple, 1.5);
    p.dot(66, 108, C.white, 9);
    p.dot(100, 108, C.white, 9);
    p.oval(66, 108, 11, 11, C.black);
    p.oval(100, 108, 11, 11, C.black);
    p.dot(71, 111, C.black, 2);
    p.dot(105, 111, C.black, 2);
    p.oval(84, 144, 9, 11, C.black, 0.5);
    p.dot(84, 145, C.black, 3);
    p.line([[34, 132], [18, 118], [30, 104]], C.purple, 2);
    p.line([[130, 134], [144, 116], [132, 102]], C.purple, 2);
    // The lamp it is afraid of.
    p.line([[172, 14], [172, 44]], C.black, 0.5);
    p.line([[172, 44], [154, 70], [190, 68], [172, 44]], C.orange, 2);
    p.dot(172, 74, C.yellow, 4);
    p.line([[160, 84], [154, 96]], C.yellow, 1);
    p.line([[172, 88], [172, 102]], C.yellow, 1);
    p.line([[184, 84], [190, 96]], C.yellow, 1);
  },
  fish(p: Pen) {
    p.fill(() => true, [6, 156, 194, 192], C.yellow, 5, 1.1, 0.03);
    p.line([[126, 164], [122, 30]], C.brown, 1);
    p.fill(inOval(92, 116, 48, 26), [44, 90, 140, 142], C.orange, 4, 1.0, 0.5);
    p.oval(92, 116, 51, 29, C.red, 1);
    p.line([[140, 116], [168, 92], [172, 140], [142, 118]], C.red, 2);
    p.line([[148, 116], [164, 108], [166, 126]], C.orange, 3);
    p.line([[48, 106], [92, 104]], C.black, 1.5);
    p.dot(60, 111, C.black, 5);
    p.dot(80, 111, C.black, 5);
    p.line([[52, 126], [62, 133], [74, 130]], C.black, 0.5);

    p.line([[60, 50], [122, 22], [186, 52]], C.red, 2);
    p.line(
      [[60, 52], [80, 46], [100, 54], [122, 46], [144, 55], [166, 47], [
        186,
        54,
      ]],
      C.red,
      1.5,
    );
    p.fill(
      (x, y) => y > 28 + Math.abs(x - 122) * 0.42 && y < 48,
      [66, 26, 180, 50],
      C.pink,
      3,
      1.05,
      0.05,
    );
    p.oval(26, 26, 12, 12, C.yellow, 2);
    p.dot(26, 26, C.yellow, 5);
  },
  sock(p: Pen) {
    const inS: Shape = (x, y) =>
      (x > 66 && x < 112 && y > 26 && y < 128) ||
      inOval(110, 138, 46, 24)(x, y) || inOval(88, 134, 24, 26)(x, y);
    const stripe = (y: number) => Math.floor((y - 26) / 20) % 2;
    p.fill(
      (x, y) => inS(x, y) && stripe(y) === 0,
      [60, 26, 160, 164],
      C.green,
      3,
      1.05,
      0.02,
    );
    p.fill(
      (x, y) => inS(x, y) && stripe(y) === 1,
      [60, 26, 160, 164],
      C.pink,
      3,
      1.05,
      0.02,
    );
    p.line(
      [
        [64, 24],
        [66, 124],
        [70, 152],
        [92, 164],
        [130, 163],
        [156, 150],
        [156, 130],
        [138, 116],
        [114, 116],
        [113, 24],
        [62, 24],
      ],
      C.black,
      0.5,
    );
    p.dot(100, 134, C.white, 4);
    p.dot(124, 136, C.white, 4);
    p.dot(98, 136, C.black, 1);
    p.dot(122, 138, C.black, 1);
    p.line([[104, 152], [112, 148], [122, 153]], C.black, 0.5);
    p.line(
      [[166, 100], [172, 88], [182, 88], [184, 98], [176, 106], [175, 116]],
      C.blue,
      1,
    );
    p.dot(175, 126, C.blue, 1);
    p.line(
      [[22, 60], [28, 50], [36, 52], [36, 60], [30, 66], [30, 73]],
      C.blue,
      0.5,
    );
    p.dot(30, 81, C.blue, 0.5);
  },
};
const face = (p: Pen) => {
  p.oval(100, 104, 50, 54, C.brown, 0.5);
  p.dot(82, 98, C.black, 1.5);
  p.dot(118, 98, C.black, 1.5);
  p.line([[100, 106], [94, 118], [102, 119]], C.brown, 0);
  p.line([[78, 130], [90, 140], [108, 141], [122, 129]], C.red, 1);
  p.dot(68, 120, C.pink, 5);
  p.dot(132, 120, C.pink, 5);
};
export const people = {
  irma(p: Pen) {
    p.fill(inOval(100, 104, 48, 52), [52, 52, 148, 156], C.skin, 5, 1.1, 0.3);
    for (let a = 3.0; a < 6.5; a += 0.42) {
      p.oval(
        100 + Math.cos(a) * 56,
        92 + Math.sin(a) * 52,
        14,
        13,
        C.grey,
        1.5,
        a,
        a + 7,
      );
    }
    face(p);
    p.oval(81, 99, 16, 14, C.blue, 0.5);
    p.oval(119, 99, 16, 14, C.blue, 0.5);
    p.line([[97, 98], [103, 98]], C.blue, 0.5);
    p.fill(
      (x, y) => y > 164 + Math.abs(x - 100) * 0.25,
      [50, 164, 150, 194],
      C.green,
      4,
      1.05,
      0.1,
    );
    for (const x of [72, 86, 100, 114, 128]) {
      p.dot(x, 170 + Math.abs(x - 100) * 0.1, C.red, 2.5);
    }
  },
  theo(p: Pen) {
    p.fill(inOval(100, 104, 48, 52), [52, 52, 148, 156], C.skin, 5, 1.1, 0.3);
    face(p);
    p.fill(
      (x, y) =>
        y > 128 && inOval(100, 112, 52, 56)(x, y) &&
        !inOval(100, 132, 24, 12)(x, y),
      [48, 128, 152, 168],
      C.brown,
      2.5,
      1.05,
      0.7,
    );
    p.fill(
      (x, y) =>
        y < 62 + Math.abs(x - 100) * 0.1 && inOval(100, 66, 56, 42)(x, y),
      [44, 24, 156, 72],
      C.red,
      4,
      1.02,
      0.05,
    );
    p.line([[42, 70], [70, 64], [130, 64], [158, 70]], C.red, 4);
    p.dot(100, 20, C.white, 7);
    p.oval(100, 20, 9, 9, C.red, 0.5);
    for (
      const [x, y] of [[20, 40], [178, 60], [24, 120], [176, 140], [184, 20], [
        14,
        180,
      ]]
    ) {
      p.line([[x - 6, y], [x + 6, y]], C.sky, 0.5);
      p.line([[x, y - 6], [x, y + 6]], C.sky, 0.5);
    }
  },
};
