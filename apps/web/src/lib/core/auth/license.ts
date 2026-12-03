import { createMemo } from 'solid-js';

/** All features are unlocked without paid-plan gating. */
export function useHasPaidAccess() {
  return createMemo((): boolean => true);
}
