import type { VariantConfig } from "./types";
import { pendulum } from "./variants/pendulum";
import { compress } from "./variants/compress";
import { sort } from "./variants/sort";
import { pulse } from "./variants/pulse";
import { waveRows } from "./variants/wave-rows";
import { snake } from "./variants/snake";
import { rain } from "./variants/rain";
import { sparkle } from "./variants/sparkle";
import { checkerboard } from "./variants/checkerboard";
import { columns } from "./variants/columns";
import { cascade } from "./variants/cascade";
import { diagonalSwipe } from "./variants/diagonal-swipe";
import { scan } from "./variants/scan";
import { fillSweep } from "./variants/fill-sweep";
import { helix } from "./variants/helix";
import { phaseShift } from "./variants/phase-shift";
import { reflectedRipple } from "./variants/reflected-ripple";
import { equalizer } from "./variants/equalizer";
import { bars } from "./variants/bars";
import { marquee } from "./variants/marquee";
import { typing } from "./variants/typing";
import { spiral } from "./variants/spiral";

/**
 * The variant registry — assembles the per-variant configs into the map the frame
 * generator looks up by camelCase variant name. Key order mirrors the historical
 * inline `VARIANT_CONFIGS` blob in `src/lib/braille-loader.ts`.
 */
export const VARIANT_CONFIGS: Record<string, VariantConfig> = {
  pendulum,
  compress,
  sort,
  pulse,
  waveRows,
  snake,
  rain,
  sparkle,
  checkerboard,
  columns,
  cascade,
  diagonalSwipe,
  scan,
  fillSweep,
  helix,
  phaseShift,
  reflectedRipple,
  equalizer,
  bars,
  marquee,
  typing,
  spiral,
};
