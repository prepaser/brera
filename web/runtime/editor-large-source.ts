import { history, historyKeymap, defaultKeymap } from "@codemirror/commands";
import { closeSearchPanel, search, searchKeymap, searchPanelOpen } from "@codemirror/search";
import { Compartment, EditorState, Text } from "@codemirror/state";
import { EditorView, keymap, lineNumbers } from "@codemirror/view";

export class LargeSourceEditor {
  readonly #view: EditorView;
  readonly #readOnly = new Compartment();
  readonly #gutter = new Compartment();
  readonly #onChange: () => void;
  readonly #onBreakpoint: (line: number) => void;
  #baseline: Text;
  #baselineText: string;
  #key: string;
  #enabled = false;

  constructor(
    parent: HTMLElement,
    text: string | Text,
    key: string,
    onChange: () => void,
    onBreakpoint: (line: number) => void,
    baseline = typeof text === "string" ? text : text.toString(),
  ) {
    this.#baselineText = baseline;
    this.#baseline = Text.of(baseline.split("\n"));
    this.#key = key;
    this.#onChange = onChange;
    this.#onBreakpoint = onBreakpoint;
    this.#view = new EditorView({ parent, state: this.state(text === baseline ? this.#baseline : text) });
  }

  get text(): string { return this.#view.state.doc.toString(); }
  get document(): Text { return this.#view.state.doc; }
  get clean(): boolean { return this.#view.state.doc.eq(this.#baseline); }
  get line(): number { return this.#view.state.doc.lineAt(this.#view.state.selection.main.head).number; }
  get lineCount(): number { return this.#view.state.doc.lines; }

  owns(key: string): boolean { return this.#key === key; }

  closeSearch(target: EventTarget | null): boolean {
    if (!(target instanceof Node) || !this.#view.dom.contains(target) || !searchPanelOpen(this.#view.state)) return false;
    return closeSearchPanel(this.#view);
  }

  setSource(text: string | Text, key: string, baseline = typeof text === "string" ? text : text.toString()): void {
    if (key !== this.#key || baseline !== this.#baselineText) {
      this.#baselineText = baseline;
      this.#baseline = Text.of(baseline.split("\n"));
    }
    if (key === this.#key && (typeof text === "string" ? text === this.#baselineText && this.clean : text === this.document)) return;
    this.#key = key;
    this.#view.setState(this.state(text === baseline ? this.#baseline : text));
  }

  setReadOnly(readOnly: boolean): void {
    this.#view.dispatch({ effects: this.#readOnly.reconfigure([
      EditorState.readOnly.of(readOnly),
      EditorView.editable.of(!readOnly),
    ]) });
  }

  setStatus(dirty: boolean, conflict: boolean): void {
    this.#view.dom.classList.toggle("editor-dirty", dirty);
    this.#view.dom.classList.toggle("editor-conflict", conflict);
  }

  setGutter(enabled: boolean, current: number, breakpoints: readonly { line: number; resolved: boolean }[]): void {
    this.#enabled = enabled;
    const markers = new Map<number, string>();
    for (const breakpoint of breakpoints) {
      if (!markers.has(breakpoint.line)) markers.set(breakpoint.line, breakpoint.resolved ? "●" : "○");
    }
    this.#view.dispatch({ effects: this.#gutter.reconfigure(lineNumbers({
      formatNumber: (line) => `${current === line ? "▶" : markers.get(line) ?? " "} ${line}`,
      domEventHandlers: {
        mousedown: (view, block, event) => {
          if (!this.#enabled) return false;
          event.preventDefault();
          this.#onBreakpoint(view.state.doc.lineAt(block.from).number);
          return true;
        },
      },
    })) });
  }

  selectLine(line: number): void {
    const target = this.#view.state.doc.line(Math.max(1, Math.min(line, this.#view.state.doc.lines)));
    this.#view.dispatch({
      selection: { anchor: target.from, head: target.to },
      effects: EditorView.scrollIntoView(target.from, { y: "center" }),
    });
  }

  destroy(): void { this.#view.destroy(); }

  private state(text: string | Text): EditorState {
    return EditorState.create({ doc: text, extensions: [
      history(),
      search(),
      this.#readOnly.of([EditorState.readOnly.of(true), EditorView.editable.of(false)]),
      this.#gutter.of(lineNumbers()),
      keymap.of([
        { key: "F9", run: (view) => {
          if (!this.#enabled) return false;
          this.#onBreakpoint(view.state.doc.lineAt(view.state.selection.main.head).number);
          return true;
        } },
        ...defaultKeymap,
        ...historyKeymap,
        ...searchKeymap,
      ]),
      EditorView.contentAttributes.of({ "aria-label": "Source editor", "aria-describedby": "editor-scene-meta", spellcheck: "false", tabindex: "0" }),
      EditorView.updateListener.of((update) => {
        if (!update.docChanged) return;
        queueMicrotask(() => this.#onChange());
      }),
      EditorView.theme({
        "&": { gridColumn: "1 / -1", height: "100%", minWidth: "0", backgroundColor: "var(--field)", color: "var(--text)" },
        ".cm-scroller": { overflow: "auto", font: "13px ui-monospace, 'Cascadia Code', 'SFMono-Regular', Consolas, monospace", lineHeight: "var(--editor-line-height, 1.45)", tabSize: "4" },
        ".cm-content": { padding: "10px 0" },
        ".cm-line": { padding: "0 10px" },
        ".cm-gutters": { backgroundColor: "var(--panel)", color: "var(--muted)", borderRight: "1px solid var(--line)" },
        ".cm-lineNumbers .cm-gutterElement": { minWidth: "44px", padding: "0 8px" },
        ".cm-activeLine": { backgroundColor: "transparent" },
        ".cm-activeLineGutter": { backgroundColor: "transparent" },
      }),
    ] });
  }
}
