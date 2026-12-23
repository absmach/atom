/**
 * What is done by hand on a board: which element is picked, the changes to it
 * one after another, undo and redo, and why a change cannot be made. The pages
 * show each change before it is written; a `Source` writes it.
 */

import type { AtomCanvas, Element, FromPage, Mark, Where } from "./board";
import { inWords, type Look } from "./looks";
import { type Draft, without } from "./protocol";
import type {
  Can,
  Change,
  Excerpt,
  Intent,
  Kept,
  Piece,
  Source,
  Target,
  Written,
} from "./source";

export type Options = {
  /** Ask an agent for a change in words: now, or kept to ask for later with
   * others. */
  ask?: (tile: string, element: Element, wish: string, now: boolean) => void;
  /** The host has a field of its own for what an agent should change, or for
   * what people say of an element: open it, with `wish` where there is one.
   * It is of all that are picked. */
  annotate?: (tile: string, elements: Element[], wish?: string) => void;
  /** For a source that writes later: how long after the last change, in
   * milliseconds. */
  pause?: number;
};

export type State = {
  tile: string | null;
  element: Element | null;
  /** Others picked with it: a change of it is made to them too. */
  also: Element[];
  can: Can | null;
  /** The element's piece of source. */
  excerpt: Excerpt | null;
  /** The theme's colours, by variable. */
  colours: Record<string, string>;
  busy: boolean;
  typing: boolean;
  copied: boolean;
  undoable: number;
  redoable: number;
  /** Whether there are changes that the source has yet to write. */
  unsaved: boolean;
  /** A change that was not made: why, and what it was. */
  refused: { why: string; wish: string } | null;
  /** What was last done. */
  said: string | null;
};

/** A change that was made: where it left the element, and where that was
 * before; or the theme's values, and those before. */
type Step =
  | { from: string | null; to: string | null }
  | { was: Record<string, string>; values: Record<string, string> };

/** An element that was picked, its places kept true as it is written. */
type Picked = Target & { tile: string; element: Element };
/** One change of all that were picked: the first is the one picked first. */
type Job = { picked: Picked[]; intent: Intent };

const DONE: Record<Intent["kind"], string> = {
  words: "Changed its text",
  look: "Changed its look",
  classes: "Changed its classes",
  duplicate: "Copied it",
  remove: "Removed it",
  group: "Put it in a box",
  insert: "Added it",
  paste: "Pasted it",
  move: "Moved it",
};

/** What is wanted, in words that an agent can go by. */
function asWish(intent: Intent): string {
  switch (intent.kind) {
    case "words":
      return `change its text from “${intent.was}” to “${intent.text}”`;
    case "look":
      return inWords(intent.look);
    case "classes":
      return `set its classes to “${intent.classes}”`;
    case "duplicate":
      return "copy it right after itself";
    case "remove":
      return "remove it";
    case "group":
      return "put it in a box";
    case "insert":
      return `add a ${intent.piece} ${intent.where} it`;
    case "paste":
      return `put this after it: ${intent.copied}`;
    case "move": {
      const to = intent.to.filter((m) => m.whole);
      return `move it ${intent.where} the ${to.at(-1)?.name ?? "other"} at ${to[0]?.at ?? "?"}`;
    }
  }
}

/** Who serves the app misses a change of a file that comes within 50 ms of
 * another. An element's changes wait for the page; the theme's wait this. */
const apart = () => new Promise<void>((r) => setTimeout(r, 100));

const ALONE = "it is done to one element at a time";
/** What can be done to several. */
const MANY = new Set<Intent["kind"]>(["look", "duplicate", "remove", "move"]);

const alikeMarks = (a: Mark[], b: Mark[]) =>
  a.length === b.length &&
  a.every((m, i) => m.at === b[i].at && m.version === b[i].version);

const cap = (s: string) => s[0].toUpperCase() + s.slice(1);

export class Editor extends EventTarget {
  state: State = {
    tile: null,
    element: null,
    also: [],
    can: null,
    excerpt: null,
    colours: {},
    busy: false,
    typing: false,
    copied: false,
    undoable: 0,
    redoable: 0,
    unsaved: false,
    refused: null,
    said: null,
  };
  #board: AtomCanvas;
  #source: Source;
  #options: Options;
  #picked: Picked | null = null;
  /** The others, and how many of them are before it in the page. */
  #also: Picked[] = [];
  #nth = 0;
  #jobs = new Set<Job>();
  #tail: Promise<unknown> = Promise.resolve();
  /** What is written and not shown yet: places the page tells are from before
   * it. `null` when they cannot be known, as when a change is undone. */
  #ahead: Written["forward"] | null = (marks) => marks;
  /** Called when the page shows what was written. */
  #settled: ((shown: boolean) => void) | null = null;
  #past: Step[] = [];
  #future: Step[] = [];
  /** What was changed, until the page shows it. */
  #done: Picked | null = null;
  /** Whether what was tried stays, of what is being written. */
  #keeps = false;
  #copied: string | null = null;
  #saving = 0;
  /** Whether the pointer is down on the board, as while something is dragged. */
  #down = false;
  #off = new AbortController();

  constructor(board: AtomCanvas, source: Source, options: Options = {}) {
    super();
    this.#board = board;
    this.#source = source;
    this.#options = options;
    const on = <T>(type: string, f: (d: T & { key: string }) => void) =>
      board.addEventListener(type, (e) => f((e as CustomEvent).detail), {
        signal: this.#off.signal,
      });
    on<Extract<FromPage, { type: "selected" }>>("selected", (d) =>
      this.#pick(d.key, d),
    );
    on<{ style: Record<string, string> }>("resized", (d) => this.look(d.style));
    on<{ marks: Mark[]; where: Where; behind?: boolean }>("dropped", (d) => {
      const to = d.behind ? this.#forward(d.marks) : d.marks;
      this.#do({ kind: "move", to, where: d.where });
    });
    on<{ text: string; was: string }>("retyped", (d) =>
      this.words(d.text, d.was),
    );
    on<{ on: boolean }>("typing", (d) => this.#set({ typing: d.on }));
    on("settled", () => this.#settled?.(true));
    on<{ colours: Record<string, string> }>("ready", (d) => {
      if (Object.keys(d.colours ?? {}).length)
        this.#set({ colours: d.colours });
      // The page was loaded again, with what was written.
      if (d.key !== this.#picked?.tile && d.key !== this.state.tile) return;
      if (this.#settled) return this.#settled(false);
      // Or with what someone else wrote.
      const at = this.#picked?.marks[0]?.at;
      if (at) this.#board.say({ type: "find", at }, d.key);
    });
    const { signal } = this.#off;
    board.addEventListener("keydown", (e) => this.#key(e), {
      capture: true,
      signal,
    });
    if (!source.save) return;
    // Not while something is done by hand: the page would change under it.
    const down = (on: boolean) => () => {
      this.#down = on;
    };
    board.addEventListener("pointerdown", down(true), {
      capture: true,
      signal,
    });
    for (const type of ["pointerup", "pointercancel"])
      globalThis.addEventListener?.(type, down(false), {
        capture: true,
        signal,
      });
    // Whoever leaves may not come back.
    const left = () => document.hidden && this.save();
    globalThis.document?.addEventListener("visibilitychange", left, { signal });
    globalThis.addEventListener?.("pagehide", () => this.save(), { signal });
  }

  /** What waits is written still. */
  close() {
    this.#off.abort();
    clearTimeout(this.#saving);
    this.#settled?.(false);
    if (this.state.unsaved)
      this.idle().then(() => this.#source.save?.().catch(() => {}));
  }

  #set(some: Partial<State>) {
    this.state = { ...this.state, ...some };
    this.dispatchEvent(new Event("change"));
  }

  // ---- What is picked ----

  #forward(marks: Mark[]) {
    return this.#ahead?.(marks) ?? [];
  }

  #pick(
    tile: string,
    {
      element,
      also = [],
      nth = 0,
      behind = false,
    }: Pick<
      Extract<FromPage, { type: "selected" }>,
      "element" | "also" | "nth" | "behind"
    >,
  ) {
    // One screen says it has none as another is picked on.
    if (!element && this.#picked && this.#picked.tile !== tile) return;
    const was = this.#picked;
    if (!element) {
      this.#picked = null;
      this.#also = [];
      this.#set({
        tile,
        element,
        also: [],
        can: null,
        excerpt: null,
        refused: null,
      });
      if (this.#settled)
        this.#board.say({ type: "written", keep: this.#keeps }, tile);
      return;
    }
    const [picked, ...others] = [element, ...also].map((element) => ({
      tile,
      element,
      marks: behind ? this.#forward(element.marks) : element.marks,
    }));
    const same = was?.tile === tile && was.element.ref === element.ref;
    // The page shows what was just done to it, as with a copy that is picked
    // in its place: what is waiting is for that. Else it stays for the element
    // it was asked for, whatever others put in its place. One that is only
    // told again is where it was.
    const mine = was !== null && was === this.#done;
    if (
      same &&
      ((mine && this.#source.left(was.marks, picked.marks)) ||
        alikeMarks(was.marks, picked.marks))
    ) {
      for (const job of this.#jobs)
        job.picked = job.picked.map((p) => (p === was ? picked : p));
      if (mine) this.#done = picked;
    }
    const alike = same && this.#also.length === others.length;
    this.#picked = picked;
    this.#also = others;
    this.#nth = nth;
    this.#set({
      tile,
      element,
      also,
      ...(alike ? {} : { can: null, excerpt: null, refused: null }),
    });
    this.#learn(picked, others).catch(() => {});
    // Another than what the page was told to pick once it shows the change.
    if (!same && behind && this.#settled)
      this.#board.say(
        { type: "written", at: picked.marks[0]?.at, keep: this.#keeps },
        tile,
      );
  }

  /** What can be done to it, and where it is written. */
  async #learn(picked: Picked, others: Picked[]) {
    const [known, ...rest] = await Promise.all(
      [picked, ...others].map((p) => this.#source.learn(p, p.element.words)),
    );
    if (this.#picked !== picked) return;
    if (!rest.length) return this.#set(known);
    const all = [known, ...rest];
    const first = (what: "look" | "duplicate" | "remove") =>
      all.map((k) => k.can[what]).find((no) => no != null) ?? null;
    this.#set({
      excerpt: null,
      can: {
        ...{ words: ALONE, classes: ALONE, group: ALONE },
        ...{ after: ALONE, inside: ALONE },
        look: first("look"),
        duplicate: first("duplicate"),
        remove: first("remove"),
      },
    });
  }

  goto(to: "parent" | "child" | "next" | "previous" | "none" | number) {
    this.#say({ type: "goto", to });
  }

  #say(m: Parameters<AtomCanvas["say"]>[0]) {
    this.#board.say(m, this.state.tile);
  }

  // ---- Changes ----

  /** Type over its words on the page. */
  type() {
    this.#say({ type: "type" });
  }

  words(text: string, was = this.state.element?.words ?? "") {
    if (text !== was) this.#do({ kind: "words", text, was });
  }

  /** Change how it looks: shown at once, then written. */
  look(look: Look) {
    if (!this.state.element) return;
    this.tryLook(look);
    this.#do({ kind: "look", look, colours: Object.keys(this.state.colours) });
  }

  /** Only show it so, as while a colour is being chosen; null as it was. */
  tryLook(look: Look | null) {
    const e = this.state.element;
    if (!look) {
      // What is being written is tried too, and stays.
      if (!this.state.busy) this.#say({ type: "untry" });
      return;
    }
    if (!e) return;
    for (const { marks, selector } of [e, ...this.state.also])
      this.#say({
        type: "try",
        key: "look",
        at: marks[0]?.at ?? null,
        selector,
        style: look,
      });
  }

  /** All of its classes, as typed. */
  classes(classes: string) {
    this.#do({ kind: "classes", classes });
  }

  duplicate() {
    this.#do({ kind: "duplicate" });
  }

  remove() {
    this.#do({ kind: "remove" });
  }

  group() {
    this.#do({ kind: "group" });
  }

  insert(piece: Piece, where: "after" | "inside") {
    this.#do({ kind: "insert", piece, where });
  }

  paste() {
    if (this.#copied) this.#do({ kind: "paste", copied: this.#copied });
  }

  /** Take its source, to paste after another. */
  async copy() {
    if (!this.#picked) return;
    if (this.#also.length) return this.#refuse(ALONE);
    const out = await this.#source.copy(this.#picked);
    if ("refused" in out) return this.#refuse(out.refused);
    this.#copied = out.text;
    // For the person's own editor too, where the browser allows it.
    navigator.clipboard?.writeText(out.text).catch(() => {});
    this.#set({ copied: true, said: "Copied: paste it after another" });
  }

  #refuse(why: string, wish = "") {
    this.#set({ refused: { why, wish } });
  }

  /** Whether there is an agent to ask. */
  get asks() {
    return !!(this.#options.ask || this.#options.annotate);
  }

  /** Write what an agent should change: in the host's own field, or in the
   * one of whoever shows the editor, who hears “annotate”. */
  async annotate(wish?: string) {
    // An agent reads the files, and the places in them.
    if (this.state.unsaved && !(await this.save())) return;
    const { tile, element, also } = this.state;
    if (!this.asks || !tile || !element) return;
    if (this.#options.annotate)
      this.#options.annotate(tile, [element, ...also], wish);
    else this.dispatchEvent(new Event("annotate"));
  }

  /** Have an agent make the change that was refused, or another. */
  async ask(wish = this.state.refused?.wish, now = true) {
    if (this.state.unsaved && !(await this.save())) return;
    const { tile, element, also } = this.state;
    if (!tile || !element || !wish) return;
    if (this.#options.annotate) this.annotate(cap(wish));
    else {
      const same = also.map((e) => `${e.name} at ${e.at ?? e.selector}`);
      const all = same.length ? `\n\nThe same for: ${same.join("; ")}` : "";
      this.#options.ask?.(tile, element, cap(wish) + all, now);
    }
    this.#set({ refused: null });
  }

  // ---- One after another ----

  /** Everything that was asked for is written, or refused. */
  async idle() {
    let tail: unknown;
    while (tail !== this.#tail) {
      tail = this.#tail;
      await tail;
    }
  }

  #queue(run: () => Promise<void>) {
    this.#set({ busy: true });
    const mine = this.#tail.then(run).finally(() => {
      if (this.#tail === mine) this.#set({ busy: false });
    });
    this.#tail = mine;
  }

  #do(intent: Intent) {
    if (!this.#picked) return;
    const many = this.#also.length > 0;
    if (many && !MANY.has(intent.kind)) return this.#refuse(ALONE);
    const picked = [this.#picked, ...this.#also];
    // Each goes beside the one it was dropped by, so that they come to stand
    // there in the order they had: after it, the last goes first.
    if (many && intent.kind === "move") {
      const [one, ...rest] = picked;
      picked.splice(0, picked.length, ...rest);
      picked.splice(this.#nth, 0, one);
      if (intent.where === "after") picked.reverse();
    }
    const job: Job = { intent, picked };
    this.#jobs.add(job);
    this.#set({ refused: null });
    this.#queue(async () => {
      let why: string | null;
      try {
        why = await this.#write(job);
      } catch (e) {
        why = (e as Error).message;
      }
      this.#jobs.delete(job);
      if (why == null) return;
      const { tile } = job.picked[0];
      this.#board.say({ type: "unwritten" }, tile);
      this.#board.say({ type: "untry" }, tile);
      this.#refuse(why, asWish(intent));
    });
  }

  /** Have all that waits written now: whether nothing waits any more. */
  async save() {
    if (!this.state.unsaved) return true;
    this.#queue(() => this.#save());
    await this.idle();
    return !this.state.unsaved;
  }

  /** Have it written once nothing else is done for a while. */
  #saveLater() {
    clearTimeout(this.#saving);
    if (!this.state.unsaved) return;
    this.#saving = setTimeout(() => {
      if (this.#down || this.state.typing) this.#saveLater();
      else this.save();
    }, this.#options.pause ?? 1500) as unknown as number;
  }

  /** The files change once for all that waited, and the pages show the same
   * before and after. */
  async #save() {
    clearTimeout(this.#saving);
    if (!this.state.unsaved || !this.#source.save) return;
    const tile = this.state.tile ?? this.#board.selected;
    if (tile) this.#board.say({ type: "writing" }, tile);
    let out: Awaited<ReturnType<NonNullable<Source["save"]>>>;
    try {
      out = await this.#source.save();
    } catch (e) {
      if (tile) this.#board.say({ type: "unwritten" }, tile);
      return this.#refuse(`it is not written yet: ${(e as Error).message}`);
    }
    if (!out) {
      if (tile) this.#board.say({ type: "unwritten" }, tile);
      return this.#set({ unsaved: false });
    }
    this.#moved(out.forward);
    const { file, undoable, redoable, lost } = out;
    if (lost) {
      const last = this.#past.splice(-lost.stood.length);
      this.#past.push(...last.filter((_, i) => lost.stood[i]));
      this.#future = [];
    }
    const said = `Wrote it in ${file}`;
    this.#set({ undoable, redoable, unsaved: false, said });
    const at = this.#picked?.marks[0]?.at;
    if (tile) await this.#shown(tile, this.#picked, at, false);
    if (lost) this.#refuse(lost.why);
  }

  /** What is picked, and what waits, goes on to where its element is now. */
  #moved(forward: Written["forward"]) {
    this.#ahead = forward;
    const all = new Set([...this.#jobs].flatMap((j) => j.picked));
    if (this.#picked) for (const p of [this.#picked, ...this.#also]) all.add(p);
    for (const p of all) p.marks = forward(p.marks);
  }

  /** Have it written, and wait until the page shows it; why not, if not. */
  async #write(job: Job, again = false): Promise<string | null> {
    const { intent } = job;
    if (!this.#source.waits?.(intent)) await this.#save();
    const [first] = job.picked;
    const { tile, marks } = first;
    const from = marks[0]?.at ?? null;
    this.#board.say({ type: "writing" }, tile);
    const changes: Change[] = job.picked.map((target) => ({ target, intent }));
    const out = await this.#source.edit(changes);
    if (!out) {
      this.#board.say({ type: "unwritten" }, tile);
      this.#board.say({ type: "forget" }, tile);
      return null;
    }
    if ("refused" in out) {
      // The page may show what someone else wrote since, and what waits is of
      // the file before that.
      if (again || !this.state.unsaved) return out.refused;
      await this.#save();
      return this.#write(job, true);
    }
    this.#moved(out.forward);
    this.#past.push({ from, to: out.at });
    this.#future = [];
    this.#set({
      undoable: out.undoable,
      redoable: out.redoable,
      said: `${DONE[intent.kind]} in ${out.file}`,
    });
    await this.#shown(tile, first, out.at, out.tried, out.drafts);
    return null;
  }

  /** Show what is not written yet, on every screen. */
  #drafts(drafts: Draft[]) {
    this.#board.drafts = drafts;
    this.#set({ unsaved: !!this.#source.save && drafts.length > 0 });
    this.#saveLater();
  }

  /** Wait until the page shows what was written, or lies in `drafts`, and pick
   * what is at `at`: or what was picked since instead of `picked`. */
  async #shown(
    tile: string,
    picked: Picked | null,
    at: string | null | undefined,
    keep: boolean,
    drafts?: Draft[],
  ) {
    if (drafts) this.#drafts(drafts);
    const drafted = !!drafts;
    const now = this.#picked;
    // The one that was picked, told again since, is still that one.
    const mine =
      now === picked ||
      (!!now &&
        now.tile === picked?.tile &&
        now.element.ref === picked.element.ref);
    const pick = mine ? at : now?.tile === tile ? now.marks[0]?.at : undefined;
    const by = new Promise<boolean>((done) => {
      const late = setTimeout(() => done(true), 5000);
      this.#settled = (shown) => {
        clearTimeout(late);
        done(shown);
      };
    });
    this.#keeps = keep;
    this.#done = mine ? now : picked;
    // Not where it picks another, as a copy.
    const same = !!pick && pick === now?.marks[0]?.at;
    const also = same ? this.#also.flatMap((p) => p.marks[0]?.at ?? []) : [];
    this.#board.say({ type: "written", at: pick, also, keep, drafted }, tile);
    const shown = await by;
    this.#settled = null;
    this.#done = null;
    this.#ahead = (marks) => marks;
    // Those are in the pages now, which show another text than they were of.
    if (!drafts && this.#board.drafts.length) this.#board.drafts = [];
    // Loaded again, it has forgotten what was picked.
    if (!shown && pick) this.#board.say({ type: "find", at: pick }, tile);
  }

  /** Show every page with other values of the theme, not written yet; null
   * takes one back. */
  tryTheme(values: Record<string, string | null>) {
    const all = Object.entries({ ...this.#board.theme, ...values });
    this.#board.theme = Object.fromEntries(
      all.filter((one): one is [string, string] => one[1] !== null),
    );
  }

  /** Write values of the theme's variables, in turn with all other changes;
   * `was` is what they are now. Fails, with the pages as they were, when
   * they cannot be. */
  theme(values: Record<string, string>, was: Record<string, string>) {
    this.tryTheme(values);
    const names = Object.keys(values);
    return new Promise<void>((done, fail) =>
      this.#queue(async () => {
        try {
          if (!this.#source.theme) throw new Error("There is no theme here");
          await this.#save();
          const kept = await this.#source.theme(values);
          this.#past.push({ was, values });
          this.#future = [];
          this.#board.themed(names);
          this.#themed(values, kept, `Changed the theme in ${kept.file}`);
          done();
          await apart();
        } catch (e) {
          this.#board.theme = without(this.#board.theme, names);
          fail(e);
        }
      }),
    );
  }

  #themed(values: Record<string, string>, kept: Kept, said: string) {
    const colours = { ...this.state.colours };
    for (const [name, value] of Object.entries(values))
      if (name in colours) colours[name] = value;
    const { undoable, redoable } = kept;
    this.#set({ colours, undoable, redoable, refused: null, said });
  }

  undo() {
    this.#step("undo");
  }

  redo() {
    this.#step("redo");
  }

  #step(way: "undo" | "redo") {
    this.#queue(async () => {
      const [out, into] =
        way === "undo"
          ? [this.#past, this.#future]
          : [this.#future, this.#past];
      const step = out.at(-1);
      // No element is written elsewhere by it: the page need not say where.
      const theme = !!step && "was" in step;
      const tile = theme ? null : (this.state.tile ?? this.#board.selected);
      const picked = this.#picked;
      if (tile) this.#board.say({ type: "writing" }, tile);
      try {
        if (!theme) this.#ahead = null;
        const kept: Kept = await this.#source[way]();
        out.pop();
        if (step) into.push(step);
        const said = `${way === "undo" ? "Put back" : "Did again in"} ${kept.file}`;
        if (step && "was" in step) {
          this.#themed(way === "undo" ? step.was : step.values, kept, said);
          return await apart();
        }
        this.#set({
          undoable: kept.undoable,
          redoable: kept.redoable,
          refused: null,
          said,
        });
        const known = way === "undo" ? step?.from : step?.to;
        const at = kept.at === undefined ? (known ?? null) : kept.at;
        if (tile) await this.#shown(tile, picked, at, false, kept.drafts);
        else if (kept.drafts) this.#drafts(kept.drafts);
      } catch (e) {
        if (tile) this.#board.say({ type: "unwritten" }, tile);
        this.#ahead = (marks) => marks;
        this.#refuse((e as Error).message);
      }
    });
  }

  // ---- Keys, as in drawing programs ----

  #key(e: KeyboardEvent) {
    if (this.#board.mode !== "edit" || e.altKey || e.isComposing) return;
    // Those typed in a field over the board are the field's.
    const at = e.composedPath()[0];
    if (at instanceof HTMLElement && at.closest("input, textarea, select"))
      return;
    const key = e.key.toLowerCase();
    const has = !!this.state.element;
    const acts: Record<string, () => void> =
      e.ctrlKey || e.metaKey
        ? {
            z: () => (e.shiftKey ? this.redo() : this.undo()),
            y: () => this.redo(),
            ...(has && !e.shiftKey
              ? {
                  d: () => this.duplicate(),
                  g: () => this.group(),
                  c: () => this.copy(),
                  v: () => this.paste(),
                }
              : {}),
          }
        : has
          ? {
              enter: () =>
                e.shiftKey
                  ? this.goto("parent")
                  : this.state.element?.words != null && !this.state.can?.words
                    ? this.type()
                    : this.goto("child"),
              tab: () => this.goto(e.shiftKey ? "previous" : "next"),
              escape: () => this.goto("none"),
              ...(this.asks && !e.shiftKey ? { a: () => this.annotate() } : {}),
              delete: () => this.remove(),
              backspace: () => this.remove(),
            }
          : {};
    const act = acts[key];
    if (!act) return;
    e.preventDefault();
    e.stopImmediatePropagation();
    act();
  }
}
