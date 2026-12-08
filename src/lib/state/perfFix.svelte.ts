// Correction en cours (page Performances) : gardée quand le joueur change de
// page, une mise à jour du système pouvant durer longtemps. Au retour, la page
// la retrouve au lieu d'en relancer une seconde.

import { api } from "$lib/api/ipc";
import type { PerfFix } from "$lib/api/types";

class PerfFixState {
  /** Corrections en cours (une, ou toutes). */
  kinds = $state<PerfFix[]>([]);
  running: Promise<string[]> | null = null;

  start(kinds: PerfFix[]): Promise<string[]> {
    if (this.running) return this.running;
    this.kinds = kinds;
    this.running = api.performanceFix(kinds).finally(() => {
      this.kinds = [];
      this.running = null;
    });
    return this.running;
  }
}

export const perfFix = new PerfFixState();
