import assert from "node:assert/strict";
import {
  clampTooltipLeft, lineSegments, nearestMarker, percentSplits, stackedShares, stackedTotal, stackedValues,
  stepPointIndex, withAlpha,
} from "./chartHelpers.ts";

assert.equal(stackedValues([null, null], 1), null);
assert.equal(stackedValues([10, null, 5], 2), 15);
assert.equal(stackedValues([10, 20], 0), 10);

assert.equal(stackedTotal([null, null, null]), null);
assert.equal(stackedTotal([0, 0, 0]), 0);
assert.equal(stackedTotal([10, null, 5]), 15);
assert.deepEqual(stackedShares([null, null]), [null, null]);
assert.deepEqual(stackedShares([0, 0]), [null, null]);
assert.deepEqual(stackedShares([10, 30, null]), [0.25, 0.75, null]);

assert.equal(withAlpha("#4e60c0", 0.14), "rgba(78, 96, 192, 0.14)");
assert.equal(withAlpha(" #ffffff ", 0), "rgba(255, 255, 255, 0)");
assert.equal(withAlpha("rgb(1, 2, 3)", 0.5), "rgb(1, 2, 3)");

// Tooltip flips to left near right edge and clamps inside narrow containers.
assert.equal(clampTooltipLeft(100, 400, 160), 112);
assert.equal(clampTooltipLeft(320, 400, 160), 148);
assert.equal(clampTooltipLeft(50, 180, 160), 8);

// Keyboard navigation steps within [0, length - 1].
assert.equal(stepPointIndex(null, 5, "ArrowLeft"), 4);
assert.equal(stepPointIndex(null, 5, "ArrowRight"), 0);
assert.equal(stepPointIndex(2, 5, "ArrowLeft"), 1);
assert.equal(stepPointIndex(0, 5, "ArrowLeft"), 0);
assert.equal(stepPointIndex(4, 5, "ArrowRight"), 4);
assert.equal(stepPointIndex(2, 5, "Home"), 0);
assert.equal(stepPointIndex(2, 5, "End"), 4);
assert.equal(stepPointIndex(0, 0, "ArrowRight"), null);
assert.equal(stepPointIndex(1, 5, "Enter"), null);

// Nearest marker within threshold.
const markers = [{ id: 1, at: 10 }, { id: 2, at: 20 }];
assert.equal(nearestMarker(markers, 105, (at) => at * 10)?.id, 1);
assert.equal(nearestMarker(markers, 150, (at) => at * 10), undefined);
assert.equal(nearestMarker(markers, 197, (at) => at * 10)?.id, 2);

assert.deepEqual(percentSplits(200), [0, 0.25, 0.5, 0.75, 1]);
assert.deepEqual(percentSplits(110), [0, 0.5, 1]);

assert.deepEqual(lineSegments([]), { points: [], solidRuns: [], gapSpans: [] });
assert.deepEqual(lineSegments([null, null, null]), { points: [], solidRuns: [], gapSpans: [] });
assert.deepEqual(lineSegments([null, 5, null]), { points: [1], solidRuns: [], gapSpans: [] });
assert.deepEqual(lineSegments([10, 20, 30]), { points: [0, 1, 2], solidRuns: [[0, 2]], gapSpans: [] });
assert.deepEqual(lineSegments([10, null, 20, null, 30]), {
  points: [0, 2, 4],
  solidRuns: [],
  gapSpans: [[0, 2], [2, 4]],
});
assert.deepEqual(lineSegments([null, 10, 20, null, 30, null, null, 40, 50, null]), {
  points: [1, 2, 4, 7, 8],
  solidRuns: [[1, 2], [7, 8]],
  gapSpans: [[2, 4], [4, 7]],
});
assert.deepEqual(lineSegments([0, null, -5, 0]), {
  points: [0, 2, 3],
  solidRuns: [[2, 3]],
  gapSpans: [[0, 2]],
});
assert.deepEqual(lineSegments([10, null, 20, 30, null, 40], 1, 4), {
  points: [2, 3],
  solidRuns: [[2, 3]],
  gapSpans: [],
});
assert.deepEqual(lineSegments([10, 20], 3, 1), { points: [], solidRuns: [], gapSpans: [] });
assert.deepEqual(lineSegments([10, undefined, Number.NaN, 20]), {
  points: [0, 3],
  solidRuns: [],
  gapSpans: [[0, 3]],
});

console.log("chart helpers checks ok");
