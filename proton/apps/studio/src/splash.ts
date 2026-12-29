// The logo that a new window begins with, from index.html: once Studio is
// shown behind it, it goes to its place in the header.

/** The logo in the header, where the one of the splash goes. */
export const PLACE = "studio-mark";

/** What public/begin.js calls a page that begins with the splash. */
const OPENING = "opening";

const FLIGHT = { duration: 420, easing: "cubic-bezier(.5,0,.1,1)" };

/** A frame is late after so many milliseconds, and Studio has settled once so
 * many in a row were not; or after `PATIENCE`, on a slow machine. */
const LATE = 40;
const ON_TIME = 4;
const PATIENCE = 1000;

let ended: Promise<void> | undefined;

/** Take the splash away, now that there is something to show: the line is
 * drawn first. Done once it is gone, and at once where there was none. */
export function endSplash() {
  ended ??= end().catch(() => {});
  return ended;
}

async function end() {
  const splash = document.getElementById("splash");
  try {
    if (splash && document.documentElement.classList.contains(OPENING))
      await play(splash);
  } finally {
    // Whatever went wrong, it does not stay in front of Studio.
    splash?.remove();
  }
}

/** Until the page draws its frames on time: building Studio holds them up, and
 * the line with them. */
async function settled() {
  const frame = () => new Promise<number>(requestAnimationFrame);
  const began = await frame();
  let last = began;
  for (let onTime = 0; onTime < ON_TIME && last - began < PATIENCE; ) {
    const now = await frame();
    onTime = now - last < LATE ? onTime + 1 : 0;
    last = now;
  }
}

async function play(splash: HTMLElement) {
  const logo = splash.querySelector("svg");
  const place = document.getElementById(PLACE);
  await settled();
  splash.classList.add("draw");
  const line = logo?.getAnimations({ subtree: true }) ?? [];
  await Promise.all(line.map((a) => a.finished));
  if (
    !logo ||
    !place ||
    matchMedia("(prefers-reduced-motion: reduce)").matches
  ) {
    await splash.animate({ opacity: 0 }, 200).finished;
    return;
  }
  const from = logo.getBoundingClientRect();
  const to = place.getBoundingClientRect();
  const x = to.left + to.width / 2 - from.left - from.width / 2;
  const y = to.top + to.height / 2 - from.top - from.height / 2;
  splash.style.pointerEvents = "none";
  place.style.visibility = "hidden";
  splash.querySelector("img")?.remove();
  try {
    splash
      .querySelector("b")
      ?.animate(
        { opacity: 0 },
        { duration: FLIGHT.duration / 3, fill: "forwards" },
      );
    splash.animate({ background: "transparent" }, FLIGHT);
    await logo.animate(
      { translate: `${x}px ${y}px`, scale: to.width / from.width },
      FLIGHT,
    ).finished;
  } finally {
    place.style.visibility = "";
  }
}
