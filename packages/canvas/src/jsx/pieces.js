/** What `insert` puts in, by name: plain elements in the theme's classes. A
 * host that shows it before it is written draws it from this too. */
export const PIECES = {
  text: { tag: "p", classes: "", text: "New text" },
  heading: { tag: "h2", classes: "text-lg font-semibold", text: "Heading" },
  button: {
    tag: "button",
    classes: "rounded-md bg-primary px-3 py-1.5 text-primary-foreground",
    text: "Button",
  },
  box: { tag: "div", classes: "rounded-md border p-4", text: "Box" },
};
