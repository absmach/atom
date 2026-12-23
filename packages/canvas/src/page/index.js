// The canvas's half for an app of React on Vite. Served before the app's own
// scripts by whoever frames it, as
// `<script type="module" src="…/index.js" data-atom-canvas data-token="…">`
// with the files beside it. An app made of something else has a file like this
// one, with its own `origins` and `updates`: see `core.js`.

import { start } from "./core.js";
import { drafts } from "./drafts.js";
import { picture } from "./picture.js";
import { react } from "./react.js";
import { redraws, reloads, vite } from "./vite.js";

const script = document.querySelector("script[data-atom-canvas]");
start(script, {
  origins: react(script?.dataset),
  updates: vite,
  reloads,
  redraws,
  drafts,
  picture,
});
