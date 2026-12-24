# @atom/canvas

A board of an app's live screens, and the editing of them by hand: click an
element to pick it, type over its words, size it, drag it to another place,
change its look, undo. Plain DOM and custom elements. Studio uses it, and any
product that can frame an app can.

It knows nothing of how the app is written. Three parts say that, and each can
be swapped alone:

| Part | Asks | Given here | Another |
|---|---|---|---|
| `origins`, in the page | Where is this element written? | `page/react.js`; `attributes(name)` in `page/core.js`, for any server or compiler that marks its elements | A framework that keeps its own records |
| `updates`, in the page | When does a change show? | `page/vite.js`; without one the page is watched | A dev server's own signal |
| `Source`, at the board | What can be done here? Write it | `jsx/source.ts`: React in JSX, with Tailwind's classes or the `style` prop | Templates, drafts on a server |

A place is a string. The page tells it, the canvas carries it, and only the
`Source` reads it: `src/app.tsx:12:4`, or an id in a database.

An agent, or a person in an editor, may write the source while someone works
on the board, and then another element may be at the same place. So a place
that can come to mean another thing says which text it is of, its `version`.
The `Source` checks both ends of a change, what is changed and where it goes,
and refuses when it cannot tell that they are still the same. For React on
Vite, whoever serves the page adds the version to each module's
`_jsxFileName`, as `?v=…` (`versionOf` in `jsx/edit.js`; `e2e/serve.mjs` shows
how). Without a version, nothing is changed by hand: it says why.

## Put it in a product

1. **Serve the page's half** into the app while it is developed, before the
   app's own scripts, with a token that only the board gets. `page/index.js` is
   the one for React on Vite. Another app has its own, as short:

   ```html
   <script type="module" data-atom-canvas data-token="…">
     import { attributes, start } from "/canvas/core.js";
     const script = document.querySelector("[data-atom-canvas]");
     start(script, { origins: attributes("data-source") });
   </script>
   ```

2. **Show the board**: `<atom-canvas>` with its `tiles`, `token` and `size`, or
   `Canvas` from `@atom/canvas/react`.

3. **Give the editor a `Source`** (`source.ts`). It is asked with intents, such
   as `{ kind: "words", text, was }` or `{ kind: "move", to, where }`, and
   answers with where the element is now, or why not in words for a person:

   ```ts
   const editor = new Editor(board, source, { ask });
   toolbar.connect(editor, board);
   inspector.connect(editor);
   ```

   For JSX, `new JsxSource(files, "classes" | "style")` needs only the files:
   `read`, `write`, `undo` and `redo`, and `theme` where the theme can be
   changed. `new Later(files, …)` (`jsx/later.ts`) takes the same, and writes
   less often: see below.

People pick several elements with Shift. Then `edit` gets a change for each, to
make all of them as one step to undo, or none. A `Source` that can make only
one at a time refuses.

The toolbar stands at the lower edge of the board, in one place however that is
moved, and what it opens stands on it. A click on an element, with either
button, has a small menu by the pointer too, with what is done most; what an
agent is told is written there. Both keep their place on the page as the board
is moved, and close as something else is pressed. A host with its own field for
`annotate` gives it to `toolbar.stand(element)`, which puts it where the
toolbar's would be, closes it on the toolbar's `leave` event, and tells
`toolbar.stand(null)` once it has.

`<atom-canvas-bar>`, or `Bar` in React, is for the foot of the board: zoom,
undo, copy and paste, and whether the screens are edited or played.
`bar.connect(editor, board)` is all it needs. It asks for another mode with a
`mode` event, and the host sets `bar.mode` and `board.mode`; a host that keeps
the steps itself says with `bar.steps` whether there are any.

`<atom-canvas-inspector>`, or `Inspector`, goes beside the board: how the picked
element looks, and how it is made. A host adds tabs of its own with
`inspector.tabs = [["theme", "Theme"]]` and an element inside with
`slot="theme"`; `slot="end"` is after the tabs. `inspector.without` names what
of a look the host cannot keep, and `inspector.why` says why nothing can be
picked for now.

While an agent changes the screens, `board.locked = "blur"` leaves them only to
be looked at, and `"clear"` does so without the blur. The `Toolbar` for React
takes `hidden` meanwhile, which first keeps a note that is half written.

The toolbar is dressed by the product. Its colours are the `--canvas-…`
variables, as the board's, and what asks the agent carries the product's own
mark and, if it wants another than “Annotate”, its own word:

```html
<atom-canvas-toolbar>
  <img slot="agent" src="/logo.svg" alt="" />
  <span slot="ask">Ask for a change</span>
</atom-canvas-toolbar>
```

In React they are the children of `Toolbar`. Without them there is no mark.

A colour is one of the theme's, or any other from a picker, which a `Source`
gets as `#rrggbb` in a `look`.

`editor.tryTheme(values)` shows every live screen with other values of the
theme's variables, and `editor.theme(values, was)` has the source write them,
as one more step to undo. A rule that holds only at times, on small screens or
in the dark, keeps its own.

### Written a little later

A `Source` with `save` keeps changes for a while. They are shown at once, as
drafts over the pages, on every screen that has the element, and written
together once nothing was changed for `pause` milliseconds (1500): the files
change once, however many changes there were, and each is still a step of its
own to undo. What a page cannot show without the source, as a copy, is written
at once, after what waits. So is all that waits before an agent is asked
through the editor, and when the editor is closed; before anything else that
reads the files, await `editor.save()`. `state.unsaved` says whether any waits.

`Later` is one for JSX. When someone else wrote a file meanwhile, it makes its
changes again on what that says now, and says which found their element gone.

A draft of it has the `version` of its place, so it is only on pages that show
that text of the file. The page's half needs `drafts`, and `redraws` where a
framework changes the page itself: React finds the page as it left it, draws
the new source, and nobody sees the one take the place of the other.

### Drafts over a finished build

A host may show a build, which nothing changes until someone says so, and keep
what people do as drafts. Then its `Source` answers `edit`, `undo` and `redo`
with `drafts`: all there are now, in their order (`Draft` in `protocol.ts`).
The board shows them on every screen that has the element, and again on a page
that loads later. When someone else changed them, set `board.drafts`. The
page's half needs the part that shows them:

```js
import { drafts } from "/canvas/drafts.js";
start(script, { origins: attributes("data-source"), drafts });
```

What a draft adds is at the place `#` and its id, so that a later one can
change it. In a copy, what was written at `src/app.tsx:12:4` is at
`#id/src/app.tsx:12:4`: `counterpart` of `jsx/edit.js` says where that is once
the copy is written. The board's event `drafted` says which found nothing on a screen.

A `paste` may be of an element that only another page has. The draft brings a
`snapshot` of how that looks without any draft: `board.snapshot(at, key)` asks
a live screen for it. What was done to the original by then shows in the copy.
A `picture` is put in place of another one. `start` takes `pictures`, a
selector, for what else than an `img` is one to people, and an element says in
`picture` what it is called.

To write them, go through the list with `change` and `shape` of
`jsx/edit.js`, and take each place through `remap` of the changes before:
`e2e/drafts.mjs` does all of it.

### Agents and people

`ask` is for what cannot be changed by hand: the canvas gives the element and
the wish in words, and the product hands them to an agent. A product with a
field of its own, for notes or comments, gives `annotate` instead, and opens it
for the elements it is told.

`board.pins` are what people said of elements, on the selected screen. One that
is `working` is shown as work about its element, on every live screen, and a
tile's `work` by its title. The event `rects` tells where each pinned element
is, or null where the screen no longer has it.

### Few pages at once

Each live screen is a whole page that runs. Give a tile a `picture`, and only
the `capacity` (4) nearest the middle are live, the picked one among them; the
others show theirs. Say `dated` when the app changed since: such a screen, and
one without a picture, is live too, up to `most` (12).

The picture lies over a page until that is drawn, and while it is out of view:
a page is white before a browser draws it.

With `board.pictures = true` the board takes those pictures itself. Give
`start` the `picture` of `page/picture.js`, and each live screen without one,
or with a `dated` one, is asked for it when nothing moves. The event `pictured`
gives `{ key, version, picture }`, with the `version` its tile had, for the host
to keep and to put on the tile. What was typed in fields is left out.

A screen's page that has to load again, as Vite asks when a file has more in it
than components, or that gets another `src`, stays in view until the new one is
drawn behind it. For another tool than Vite, give `start` a `reloads` as in
`page/vite.js`.

## Try and test it

- `node e2e/serve.mjs plain` (or `tailwind`) prints the address of a board with
  an app to change.
- `pnpm e2e` tests it in a browser: `edit.mjs` on React, `templates.mjs` on
  pages that a server draws, with a `Source` of its own, and `drafts.mjs` on a
  finished build that two windows keep drafts over. `edit.mjs --later yes` runs
  the same tests with changes that wait, and those of waiting itself.
  `flash.mjs` counts the frames in which a screen is blank.
