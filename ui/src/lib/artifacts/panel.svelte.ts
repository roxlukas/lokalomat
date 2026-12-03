/**
 * The document open on the computer (ADR 0051): a panel beside the chat, or the whole
 * window after "full screen". The phone always shows it on the full screen.
 */
import type { Artifact } from './artifacts';

class ArtifactPanel {
  artifact = $state<Artifact | null>(null);
  full = $state(false);

  show(artifact: Artifact): void {
    this.artifact = artifact;
  }

  close(): void {
    this.artifact = null;
    this.full = false;
  }
}

export const artifactPanel = new ArtifactPanel();
