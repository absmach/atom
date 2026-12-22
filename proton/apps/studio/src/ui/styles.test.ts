import { expect, test } from "vitest";
import { choose, chosen, GROUPS } from "./styles";

const group = (key: string) => {
  const g = GROUPS.find((g) => g.key === key);
  if (!g) throw new Error(key);
  return g;
};

test("a choice replaces its group's class where it was", () => {
  const fill = group("background");
  expect(choose("p-2 bg-muted rounded", fill, "bg-primary")).toBe(
    "p-2 bg-primary rounded",
  );
  expect(choose("p-2", fill, "bg-card")).toBe("p-2 bg-card");
  expect(choose("bg-muted p-2", fill, null)).toBe("p-2");
  expect(choose("", fill, "bg-card")).toBe("bg-card");
});

test("text colour, size and alignment are groups of their own", () => {
  const classes = "text-sm text-muted-foreground text-left";
  expect(chosen(classes, group("size"))).toBe("text-sm");
  expect(chosen(classes, group("color"))).toBe("text-muted-foreground");
  expect(chosen(classes, group("align"))).toBe("text-left");
  expect(choose(classes, group("color"), "text-primary")).toBe(
    "text-sm text-primary text-left",
  );
  expect(choose(classes, group("size"), "text-xl")).toBe(
    "text-xl text-muted-foreground text-left",
  );
  expect(chosen("text-red-500/50", group("color"))).toBe("text-red-500/50");
  expect(chosen("text-balance", group("color"))).toBeNull();
});

test("what a variant sets is left alone, and so is what is not the group's", () => {
  const fill = group("background");
  const classes = "bg-card hover:bg-muted bg-gradient-to-r bg-cover";
  expect(choose(classes, fill, "bg-primary")).toBe(
    "bg-primary hover:bg-muted bg-gradient-to-r bg-cover",
  );
  expect(chosen("md:rounded-lg", group("radius"))).toBeNull();
  expect(choose("rounded-t-lg rounded", group("radius"), "rounded-full")).toBe(
    "rounded-t-lg rounded-full",
  );
  expect(choose("px-4 p-2", group("padding"), "p-6")).toBe("px-4 p-6");
});

test("twice the same group leaves one", () => {
  expect(choose("bg-card x bg-muted", group("background"), "bg-accent")).toBe(
    "bg-accent x",
  );
});
