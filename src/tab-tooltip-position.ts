// Where the tab tooltip's bubble goes (CYBERNEURA-DEV-1467). Kept free of the DOM so that it can be
// tested with node (`pnpm test:tooltip`).

/** Gap between the window edge and the bubble */
export const EDGE_MARGIN = 8;
/** How close the arrow may get to the bubble's rounded corners */
export const ARROW_INSET = 12;

export interface TooltipPlacement {
  /** Left edge of the bubble, in viewport px */
  left: number;
  /** Center of the arrow, measured from the bubble's left edge */
  arrowX: number;
}

/**
 * Centers the bubble under the tab and keeps it inside the window. When it has to be pushed
 * sideways, the arrow moves along the bubble so that it still points at the middle of the tab
 * (clamped away from the rounded corners).
 *
 * @param anchorLeft left edge of the tab
 * @param anchorWidth width of the tab
 * @param bubbleWidth measured width of the bubble
 * @param viewportWidth width of the window
 */
export function placeTooltip(
  anchorLeft: number,
  anchorWidth: number,
  bubbleWidth: number,
  viewportWidth: number,
): TooltipPlacement {
  const anchorCenter = anchorLeft + anchorWidth / 2;
  const maxLeft = viewportWidth - EDGE_MARGIN - bubbleWidth;
  // A bubble wider than the window sticks to the left margin (maxLeft < EDGE_MARGIN)
  const left = Math.max(EDGE_MARGIN, Math.min(anchorCenter - bubbleWidth / 2, maxLeft));
  const arrowMax = Math.max(ARROW_INSET, bubbleWidth - ARROW_INSET);
  const arrowX = Math.max(ARROW_INSET, Math.min(anchorCenter - left, arrowMax));
  return { left, arrowX };
}
