import { test } from "node:test";
import assert from "node:assert/strict";
import { keepImageTiles } from "../src/image-tiles.ts";

/** The scaling of xterm-addon-image 0.5's ImageRenderer */
function setup() {
  const renderer = {
    _rescaleImage(spec: any, width: number) {
      if (width === spec.actualWidth) return;
      spec.actualWidth = width;
      spec.actual =
        width === spec.origCellSize.width
          ? spec.orig
          : { width: Math.ceil((spec.orig.width * width) / spec.origCellSize.width) };
    },
  };
  keepImageTiles({ _renderer: renderer }, (image, width, height) => ({ width, height, from: image }));
  return renderer;
}

test("the number of columns stays the printed one at every character width", () => {
  const renderer = setup();
  for (const [image, printed] of [[160, 8], [168, 8], [16, 8], [1, 8], [101, 7.8125], [168, 8.5]]) {
    const spec: any = { orig: { width: image }, origCellSize: { width: printed }, actualWidth: printed };
    spec.actual = spec.orig;
    const columns = Math.ceil(image / printed);
    for (let width = 4; width < 24; width += 0.0625) {
      renderer._rescaleImage(spec, width);
      assert.equal(Math.ceil(spec.actual.width / width), columns, `${image}px printed at ${printed}, now ${width}`);
    }
  }
});

test("rounding errors do not add a column at the widths the DOM renderer produces", () => {
  // The DOM renderer's character width is a whole number of pixels divided by the number of columns
  for (let terminal = 20; terminal <= 240; terminal++) {
    for (const wanted of [7.8125, 8.4, 9.63]) {
      const renderer = setup();
      const width = Math.round(terminal * wanted) / terminal;
      for (let columns = 1; columns <= terminal; columns++) {
        const spec: any = { orig: { width: columns * 10 }, origCellSize: { width: 10 }, actualWidth: 10 };
        renderer._rescaleImage(spec, width);
        assert.equal(Math.ceil(spec.actual.width / width), columns, `${columns} of ${terminal} columns at ${width}`);
      }
    }
  }
});

test("the whole original is scaled, so no edge is cut off", () => {
  const renderer = setup();
  const spec: any = { orig: { width: 150 }, origCellSize: { width: 10 }, actualWidth: 10 };
  renderer._rescaleImage(spec, 9.5);
  assert.equal(spec.actual.from, spec.orig);
  assert.equal(spec.actual.width, 142);
});

test("the original image is used as is at the printed width", () => {
  const renderer = setup();
  const spec: any = { orig: { width: 160 }, origCellSize: { width: 8 }, actualWidth: 8 };
  renderer._rescaleImage(spec, 7.8125);
  renderer._rescaleImage(spec, 8);
  assert.equal(spec.actual, spec.orig);
});

test("an addon with another shape is left alone", () => {
  assert.doesNotThrow(() => keepImageTiles({}, () => ({ width: 0, height: 0 })));
});
