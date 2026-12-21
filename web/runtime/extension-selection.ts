import type { ExtensionManifest, ExtensionSource } from "./extension.js";
import { compareUtf8 } from "./extension-patch.js";

interface Selection {
  sources: readonly ExtensionSource[];
  manifests: readonly (ExtensionManifest & { automatic?: boolean })[];
}

export class ExtensionSelection {
  #current: Selection = { sources: [], manifests: [] };
  #draft: Selection | null = null;

  get selected(): Selection {
    return this.#draft ?? this.#current;
  }

  get pending(): boolean {
    return this.#draft !== null;
  }

  adopt(selection: Selection): void {
    this.#current = selection;
    this.#draft = null;
  }

  refresh(manifests: Selection["manifests"]): void {
    this.#current.manifests = manifests;
  }

  edit(selection: Selection, preserveAutomatic: boolean): void {
    if (!preserveAutomatic) {
      this.#draft = selection;
      return;
    }
    this.#draft = {
      sources: [...this.#current.sources.filter(source => source.automatic), ...selection.sources],
      manifests: [...this.#current.manifests.filter(manifest => manifest.automatic), ...selection.manifests]
        .sort((a, b) => a.priority - b.priority || compareUtf8(a.id, b.id)),
    };
  }

  leaveGame(): void {
    this.adopt({
      sources: this.selected.sources.filter(source => !source.automatic),
      manifests: this.selected.manifests.filter(manifest => !manifest.automatic),
    });
  }
}
