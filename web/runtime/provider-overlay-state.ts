import type { OverlayStateRecord } from "./provider-types.js";

export const OVERLAY_STATE_DATABASE = "brera-overlay-states";
export const OVERLAY_STATE_STORE = "entries";
export const MAX_OVERLAY_STATES_PER_SCOPE = 4096;
export const OVERLAY_RESERVATION_MS = 5 * 60 * 1000;

export const volatileOverlayStates = new Map<string, OverlayStateRecord>();
export const overlayMutationTails = new Map<string, Promise<void>>();
export const overlayReadGroups = new Map<string, {
  readonly base: Promise<void>;
  readonly settled: Promise<void>;
  readonly release: () => void;
  pending: number;
}>();
