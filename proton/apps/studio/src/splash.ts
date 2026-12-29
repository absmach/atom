// The logo that a new window begins with, from index.html: once Studio is
// shown behind it, it goes to its place in the header.

/** The logo in the header, where the one of the splash goes. */
export const PLACE = "studio-mark";

/** What public/begin.js calls a page that begins with the splash. */
const OPENING = "opening";

const FLIGHT = { duration: 420, easing: "cubic-bezier(.5,0,.1,1)" };

let leaving = false;

/** Take the splash away, now that there is something to show: after its line
 * is drawn, so that it is never cut short. */
export async function endSplash() {
  const splash = document.getElementById("splash");
  if (!splash || leaving) return;
  leaving = true;
  try {
    if (document.documentElement.classList.contains(OPENING)) await fly(splash);
  } finally {
    // Whatever went wrong, it does not stay in front of Studio.
    splash.remove();
  }
}

async function fly(splash: HTMLElement) {
  const drawn = splash
    .getAnimations({ subtree: true })
    .filter((a) => a.effect?.getTiming().iterations !== Infinity);
  await Promise.all(drawn.map((a) => a.finished));
  const logo = splash.querySelector("svg");
  const place = document.getElementById(PLACE);
  if (
    !logo ||
    !place ||
    matchMedia("(prefers-reduced-motion: reduce)").matches
  ) {
    await splash.animate({ opacity: 0 }, 200).finished;
    return;
  }
  // As far as it has turned, and on until it is upright; or back, when it
  // has only begun to turn.
  const angle = Number.parseFloat(getComputedStyle(logo).rotate) || 0;
  logo.style.animation = "none";
  const from = logo.getBoundingClientRect();
  const to = place.getBoundingClientRect();
  // Both turn, and so grow, about the middle of the knot.
  const middle = (b: DOMRect) => [
    b.left + b.width * 0.54,
    b.top + b.height * 0.5125,
  ];
  const [x, y] = middle(to).map((at, i) => at - middle(from)[i]);
  splash.style.pointerEvents = "none";
  place.style.visibility = "hidden";
  try {
    splash
      .querySelector("b")
      ?.animate(
        { opacity: 0 },
        { duration: FLIGHT.duration / 3, fill: "forwards" },
      );
    splash.animate({ background: "transparent" }, FLIGHT);
    await logo.animate(
      [
        { rotate: `${angle}deg` },
        {
          translate: `${x}px ${y}px`,
          scale: to.width / from.width,
          rotate: angle > 45 ? "360deg" : "0deg",
        },
      ],
      FLIGHT,
    ).finished;
  } finally {
    place.style.visibility = "";
  }
}
