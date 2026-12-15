import { cn } from "./lib/utils";

/** Vector "a" wordmark extracted from Tenor Sans Regular (SIL OFL 1.1).
 *
 *  THE PATH IS EXTRACTED, NOT DRAWN. It is the actual `a` outline from
 *  `TenorSans-Regular.ttf` — the same face the previous "ar" mark was taken
 *  from — under the SAME scale (0.098806) and baseline (svg y=86) that mark
 *  used, so the two sit at one font size rather than merely one box.
 *
 *  ⚠ WHICH MEANS IT IS SHORTER THAN THE "ar" IT REPLACED, AND THAT IS THE
 *  POINT. The "ar" filled y 15.65..86 because its `r` has an ascender; an `a`
 *  is an x-height letter and lands at y 35.51..87.19 at this size. Scaling it
 *  UP to fill the old box would make it a different font size from every other
 *  use of this face — the mark would no longer match the wordmark it stands for.
 *  The glyph is centred on x=50 and left at its true proportions.
 *
 *  Uses `currentColor` with a transparent background so it renders crisply at
 *  any DPI in both light and dark themes without a baked-in square backdrop. */
export function ArchimedesLogo({ className }: { className?: string }) {
  return (
    <svg
      viewBox="0 0 100 100"
      fill="currentColor"
      fillRule="evenodd"
      role="img"
      aria-label="Archimedes"
      className={cn("select-none pointer-events-none", className)}
    >
      <path d="M51.38 35.51Q58.6 35.51 62.55 37.54Q66.5 39.56 68.33 42.82Q70.16 46.08 70.45 50.33Q70.75 54.58 70.75 59.03V86H62.75V81.16Q59.88 83.93 55.43 85.56Q50.99 87.19 46.54 87.19Q42.29 87.19 39.03 85.7Q35.77 84.22 33.6 81.85Q31.42 79.48 30.34 76.51Q29.25 73.55 29.25 70.49Q29.25 67.33 30.44 64.16Q31.62 61 33.99 58.48Q36.36 55.96 39.82 54.38Q43.28 52.8 47.73 52.8Q52.17 52.8 56.18 54.53Q60.18 56.26 62.75 59.42V55.17Q62.75 47.07 60.33 43.12Q57.9 39.17 51.48 39.17Q48.72 39.17 46.64 39.86Q44.57 40.55 42.94 41.78Q41.31 43.02 39.92 44.85Q38.54 46.68 37.16 48.95L32.02 43.81Q33.4 42.33 34.93 40.85Q36.46 39.36 38.69 38.18Q40.91 36.99 43.97 36.25Q47.04 35.51 51.38 35.51ZM62.75 66.44Q62.25 65.25 61.31 63.67Q60.37 62.09 58.89 60.61Q57.41 59.12 55.34 58.09Q53.26 57.05 50.4 57.05Q47.53 57.05 45.16 58.19Q42.79 59.32 41.16 61.15Q39.53 62.98 38.64 65.45Q37.75 67.92 37.75 70.59Q37.75 73.75 38.88 76.07Q40.02 78.39 41.8 80.02Q43.58 81.65 45.75 82.44Q47.93 83.23 49.9 83.23Q51.78 83.23 53.71 82.54Q55.63 81.85 57.36 80.62Q59.09 79.38 60.47 77.7Q61.86 76.02 62.75 74.04Z" />
</svg>
  );
}
