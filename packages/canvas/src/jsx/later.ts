/**
 * Changes of JSX that are shown at once, as drafts over the pages, and written
 * together a little later: the files change once, and the pages with them,
 * however many changes there were. Each stays a step of its own to undo.
 *
 * What the pages cannot show without the source, a copy or something new, is
 * written at once.
 */

import type { Draft, Mark } from "../protocol";
import type {
  Change,
  Intent,
  Kept,
  Refused,
  Saved,
  Source,
  Target,
  Written,
} from "../source";
import {
  type FileChange,
  type Files,
  fileOf,
  JsxSource,
  Stale,
  type Styling,
} from "./source";

/** A change that was made here: nothing but `written` where it was made
 * before, or is of the theme. */
type Step = {
  /** Whether the files have it, or had it until it was undone. */
  written: boolean;
  change?: FileChange;
  /** Where the element is in the file once it is made. */
  to?: string | null;
  /** What was asked for, to work it out again. */
  asked?: Change[];
  /** What the pages show for it, while they show the files as they were. */
  drafts?: Draft[] | null;
};

const DRAWN = new Set<Intent["kind"]>([
  "words",
  "look",
  "classes",
  "move",
  "remove",
]);

export class Later implements Source {
  #files: Files;
  #source: JsxSource;
  #done: Step[] = [];
  #undone: Step[] = [];
  /** What files will say, where something of them waits. */
  #texts = new Map<string, string>();
  /** What whoever keeps the files last said. */
  #kept: Kept = { file: "", undoable: 0, redoable: 0 };
  /** Whether what they have to do again follows from what was undone: not
   * once another change was made, which they do not know of yet. */
  #follows = true;
  #saving: Promise<Saved | null> | null = null;
  #ids = 0;

  constructor(files: Files, styling: Styling) {
    this.#files = files;
    this.#source = new JsxSource(
      {
        read: async (at) => {
          const text = this.#texts.get(fileOf(at));
          return text === undefined ? files.read(at) : { text };
        },
        write: (changes, drafts) => this.#write(changes, drafts),
        theme: async (values) => {
          if (!files.theme) throw new Error("the theme is not changed here");
          const kept = await files.theme(values);
          this.#made({ written: true });
          return this.#told(kept);
        },
        undo: () => this.#back(),
        redo: () => this.#again(),
      },
      styling,
    );
  }

  learn(target: Target, words: string | null) {
    return this.#source.learn(target, words);
  }
  left(was: Mark[], now: Mark[]) {
    return this.#source.left(was, now);
  }
  copy(target: Target) {
    return this.#source.copy(target);
  }
  theme(values: Record<string, string>) {
    return this.#source.theme(values);
  }
  undo() {
    return this.#source.undo();
  }
  redo() {
    return this.#source.redo();
  }
  waits(intent: Intent) {
    return DRAWN.has(intent.kind);
  }

  async edit(changes: Change[]): Promise<Written | Refused | null> {
    // As they are now: the editor keeps its own true to what is written.
    const asked = changes.map(({ target, intent }) => ({
      target: { marks: [...target.marks] },
      intent,
    }));
    const out = await this.#source.edit(changes);
    if (!out || "refused" in out) return out;
    const step = Object.assign(this.#done[this.#done.length - 1], {
      asked,
      to: out.at,
    });
    if (step.written) return out;
    // The page has it where it was: no source changed.
    const at = placeOf(step, "to") ?? null;
    return { ...out, at, forward: (marks) => marks };
  }

  async save() {
    this.#saving ??= this.#save().finally(() => {
      this.#saving = null;
    });
    return this.#saving;
  }

  async #save(): Promise<Saved | null> {
    let waiting = this.#waiting();
    if (!waiting.length) return null;
    let lost: Saved["lost"];
    try {
      this.#told(await this.#files.write(waiting.map(changeOf)));
    } catch (e) {
      if (!(e instanceof Stale)) throw e;
      // Someone else wrote a file meanwhile: each once more, on that.
      lost = await this.#remake(waiting);
      waiting = this.#waiting();
      if (waiting.length)
        this.#told(await this.#files.write(waiting.map(changeOf)));
    }
    const texts = new Map(this.#texts);
    this.#texts.clear();
    for (const step of waiting) step.written = true;
    // The places that drafts are at are of the files as they were.
    for (const step of [...waiting, ...this.#undone]) step.drafts = null;
    return {
      ...this.#counted(),
      lost,
      forward: (marks) => this.#source.forward(marks, texts),
    };
  }

  /** Make each again in what the files say now; what could not be. */
  async #remake(steps: Step[]): Promise<Saved["lost"]> {
    this.#done.splice(-steps.length);
    this.#source.drop(steps.length);
    this.#texts.clear();
    let why = "";
    const stood: boolean[] = [];
    for (const { asked = [] } of steps) {
      const out = await this.edit(asked);
      if (out && "refused" in out) why ||= out.refused;
      stood.push(!!out && !("refused" in out));
    }
    return why ? { why, stood } : undefined;
  }

  #waiting() {
    return this.#done.filter((step) => !step.written);
  }

  // ---- What the source has for files ----

  /** Kept until later where the pages can show it: else written. */
  async #write(changes: FileChange[], drafts?: Omit<Draft, "id">[] | null) {
    const [change] = changes;
    if (!drafts) {
      const kept = await this.#files.write(changes);
      this.#made({ written: true, change });
      return this.#told(kept);
    }
    this.#made({
      written: false,
      change,
      drafts: drafts.map((d) => ({ ...d, id: String(++this.#ids) })),
    });
    this.#follows = false;
    this.#say(change.at);
    return this.#shown(change.at);
  }

  async #back(): Promise<Kept> {
    const step = this.#done.at(-1) ?? { written: true };
    if (step.written) this.#told(await this.#files.undo());
    this.#done.pop();
    this.#undone.push(step);
    const at = placeOf(step, "from");
    if (step.written) return { ...this.#counted(), at };
    this.#say(changeOf(step).at);
    return { ...this.#shown(changeOf(step).at), at };
  }

  async #again(): Promise<Kept> {
    const step = this.#undone.at(-1) ?? { written: true };
    if (!this.#undone.length && !this.#follows)
      throw new Error("there is nothing to do again");
    if (step.written) this.#told(await this.#files.redo());
    // Undone before the rest was written.
    else if (!step.drafts) {
      this.#told(await this.#files.write([changeOf(step)]));
      step.written = true;
    }
    this.#undone.pop();
    this.#done.push(step);
    const at = placeOf(step, "to");
    if (step.written) return { ...this.#counted(), at };
    this.#say(changeOf(step).at);
    return { ...this.#shown(changeOf(step).at), at };
  }

  #made(step: Step) {
    this.#done.push(step);
    this.#undone = [];
  }

  /** Have the file of a place say what it will. */
  #say(at: string) {
    const file = fileOf(at);
    const last = this.#waiting().findLast(
      (step) => fileOf(changeOf(step).at) === file,
    );
    if (last) this.#texts.set(file, changeOf(last).after);
    else this.#texts.delete(file);
  }

  #told(kept: Kept) {
    this.#kept = kept;
    this.#follows = true;
    return this.#counted();
  }

  /** What can be undone and done again, there and here. */
  #counted(): Kept {
    const { file, undoable, redoable } = this.#kept;
    const theirs = this.#undone.filter((step) => step.written).length;
    return {
      file,
      undoable: undoable + this.#waiting().length,
      redoable:
        this.#undone.length +
        (this.#follows ? Math.max(0, redoable - theirs) : 0),
    };
  }

  #shown(at: string): Kept {
    return {
      ...this.#counted(),
      file: fileOf(at),
      drafts: this.#waiting().flatMap((step) => step.drafts ?? []),
    };
  }
}

const changeOf = (step: Step) => step.change as FileChange;

/** Where the page has the element of a change, before it or after: nothing
 * where that is not known here. */
function placeOf(
  { change, to, drafts }: Step,
  end: "from" | "to",
): string | null | undefined {
  if (!change || to === undefined) return undefined;
  if (end === "to" && to === null) return null;
  if (drafts) return drafts[0].at;
  return end === "from" ? change.at : to;
}
