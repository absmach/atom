// What index.html needs before anything is painted. A file of its own, since
// Studio's pages run no script that is written into them.
{
  const page = document.documentElement;

  // The theme, as next-themes finds it later: or a dark Studio begins with a
  // white flash.
  let theme = null;
  try {
    theme = localStorage.getItem("theme");
  } catch {}
  if (theme !== "light" && theme !== "dark")
    theme = matchMedia("(prefers-color-scheme: dark)").matches
      ? "dark"
      : "light";
  page.classList.add(theme);

  // The logo only in a window that was just opened, which its address says:
  // not on a reload, nor on the way to another project.
  if (new URLSearchParams(location.hash.slice(1)).has("new"))
    page.classList.add("opening");
}
