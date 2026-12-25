// Keeps inline images whole when the character width changes. Independent of Tauri and xterm, read directly from tests/.

interface ImageSpec {
  orig?: { width: number };
  origCellSize: { width: number };
  actual?: { width: number; height: number };
}

/** The private ImageRenderer of xterm-addon-image 0.5 */
interface ImageRenderer {
  _rescaleImage(spec: ImageSpec, width: number, height: number): void;
}

/**
 * An image is cut into character-sized tiles, numbered row by row when it is printed. After the character width
 * changes (another renderer, display or font size) the addon counts the columns again from the scaled image, whose
 * width is rounded up: that can give one column more, and every row after the first shows the wrong tiles.
 * Scale it to the original number of columns instead (less than one pixel narrower).
 */
export function keepImageTiles(addon: unknown, scale: (image: unknown, width: number, height: number) => { width: number; height: number }): void {
  const renderer = (addon as { _renderer?: ImageRenderer })._renderer;
  if (typeof renderer?._rescaleImage !== "function") {
    return;
  }
  const rescale = renderer._rescaleImage;
  renderer._rescaleImage = function (spec, width, height) {
    const before = spec.actual;
    rescale.call(this, spec, width, height);
    if (!spec.orig || !spec.actual || spec.actual === before || spec.actual === spec.orig) {
      return;
    }
    const columns = Math.ceil(spec.orig.width / spec.origCellSize.width);
    // Checked with the addon's own division: 568 / (1136 / 118) comes out just above 59 and would count as 60 columns
    let fitting = spec.actual.width;
    while (Math.ceil(fitting / width) > columns) {
      fitting--;
    }
    if (fitting !== spec.actual.width) {
      spec.actual = scale(spec.orig, fitting, spec.actual.height);
    }
  };
}

export function scaleImage(image: unknown, width: number, height: number): HTMLCanvasElement {
  const canvas = document.createElement("canvas");
  canvas.width = width;
  canvas.height = height;
  canvas.getContext("2d")?.drawImage(image as CanvasImageSource, 0, 0, width, height);
  return canvas;
}
