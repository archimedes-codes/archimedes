import { cn } from "./lib/utils";

/** Vector "a" wordmark extracted from Tenor Sans Regular (SIL OFL 1.1).
 *
 *  THE PATH IS EXTRACTED, NOT DRAWN. It is the actual `a` outline from
 *  `TenorSans-Regular.ttf` — the same face the previous "ar" mark was taken
 *  from — mapped onto svg y 12.00..88.00, which is the band Fulcrum's "f"
 *  occupies, so the two products' icons measure the same.
 *
 *  ⚠ THE HEIGHT IS THE CONTRACT, NOT THE POINT SIZE. Three scales have been
 *  tried for this glyph and only the third is shipped:
 *
 *    0.098806  the "ar"'s own scale, matched to the FONT SIZE. Wrong: the `r`
 *              has an ascender and an `a` does not, so side by side with an
 *              ascender letter the `a` reads as a smaller size rather than a
 *              different letter — measured 360px against the "f"'s 388px.
 *    0.134512  matched to the "ar"'s own BOX (y 15.65..86, height 70.35). Wrong
 *              for the same reason one step on: it corrected the letter without
 *              correcting the reference, and still measured 360px.
 *    0.145315  matched to Fulcrum's "f" as SHIPPED (y 12.00..88.00, height
 *              76.00) — 0.758 of the disc. This is the one, because the thing
 *              being matched is the icon a person sees next to the other one.
 *
 *  Consequence, stated rather than hidden: at 1.47x the "ar"'s scale this `a` is
 *  not the point size any other use of this face sits at. That is the trade. The
 *  mark is an icon, and two icons of one product family should not differ in
 *  height because their letters happen to have different ascenders.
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
      <path d="M52.03 12Q62.64 12 68.46 14.98Q74.27 17.96 76.96 22.75Q79.64 27.55 80.08 33.8Q80.52 40.05 80.52 46.59V86.26H68.75V79.14Q64.53 83.2 57.99 85.6Q51.45 88 44.91 88Q38.67 88 33.87 85.82Q29.07 83.64 25.88 80.15Q22.68 76.67 21.08 72.31Q19.48 67.95 19.48 63.44Q19.48 58.79 21.23 54.14Q22.97 49.49 26.46 45.79Q29.95 42.08 35.03 39.76Q40.12 37.43 46.66 37.43Q53.2 37.43 59.08 39.97Q64.97 42.52 68.75 47.17V40.92Q68.75 29 65.19 23.19Q61.63 17.38 52.18 17.38Q48.11 17.38 45.06 18.39Q42.01 19.41 39.61 21.23Q37.21 23.04 35.18 25.73Q33.14 28.42 31.11 31.76L23.55 24.21Q25.59 22.03 27.84 19.85Q30.09 17.67 33.36 15.92Q36.63 14.18 41.14 13.09Q45.64 12 52.03 12ZM68.75 57.48Q68.02 55.74 66.64 53.41Q65.26 51.09 63.08 48.91Q60.9 46.73 57.85 45.2Q54.8 43.68 50.58 43.68Q46.37 43.68 42.88 45.35Q39.39 47.02 36.99 49.71Q34.6 52.4 33.29 56.03Q31.98 59.66 31.98 63.59Q31.98 68.24 33.65 71.65Q35.32 75.07 37.94 77.46Q40.55 79.86 43.75 81.02Q46.95 82.19 49.85 82.19Q52.62 82.19 55.45 81.17Q58.28 80.15 60.83 78.34Q63.37 76.52 65.4 74.05Q67.44 71.58 68.75 68.67Z" />
</svg>
  );
}
