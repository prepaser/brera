import type { EditorSourceReader } from "./editor.js";
import type { ProgramSource } from "./protocol.js";
import { abortableHostWait } from "./runtime-helpers.js";

export interface EditorSourceReadToken {
  readonly attachment: number;
  readonly reader: EditorSourceReader | null;
  readonly controller: AbortController;
}

export class EditorSourceSession {
  #reader: EditorSourceReader | null = null;
  #attachment = 0;
  #activeRead: EditorSourceReadToken | null = null;

  get reader(): EditorSourceReader | null {
    return this.#reader;
  }

  replace(reader: EditorSourceReader | null): void {
    const previous = this.#reader;
    this.#attachment += 1;
    this.cancelRead();
    this.#reader = reader;
    if (previous && previous !== reader) void previous.close().catch(() => undefined);
  }

  beginRead(): EditorSourceReadToken {
    this.cancelRead();
    const token: EditorSourceReadToken = {
      attachment: this.#attachment,
      reader: this.#reader,
      controller: new AbortController(),
    };
    this.#activeRead = token;
    return token;
  }

  isCurrent(token: EditorSourceReadToken): boolean {
    return this.#activeRead === token &&
      token.attachment === this.#attachment &&
      !token.controller.signal.aborted;
  }

  async read(
    token: EditorSourceReadToken,
    index: number,
    fallback?: ProgramSource,
  ): Promise<ProgramSource | undefined> {
    token.controller.signal.throwIfAborted();
    const source = token.reader
      ? await abortableHostWait(
          token.reader.read(index, token.controller.signal),
          token.controller.signal,
        )
      : fallback;
    token.controller.signal.throwIfAborted();
    return source;
  }

  cancelRead(): void {
    this.#activeRead?.controller.abort();
    this.#activeRead = null;
  }
}
