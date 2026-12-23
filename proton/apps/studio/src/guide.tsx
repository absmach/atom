import { cn } from "@atom/ui/cn";
import {
  Dialog,
  DialogContent,
  DialogTitle,
  DialogTrigger,
} from "@atom/ui/dialog";
import { Input } from "@atom/ui/input";
import { MarkdownText } from "@atom/ui/markdown";
import { anchor, headings } from "@atom/ui/markdown-guide";
import { Link, useNavigation } from "@atom/ui/navigation";
import { useQuery } from "@tanstack/react-query";
import * as React from "react";
import { ask } from "./server";

type Place = { heading: string | null; line: string };
type Page = {
  slug: string;
  section: string;
  title: string;
  about: string;
  body: string;
  places: Place[];
};

const address = (slug: string, heading?: string | null) =>
  `/guide?page=${slug}${heading ? `&at=${anchor(heading)}` : ""}`;

function usePages(query: string) {
  return useQuery({
    queryKey: ["guide", query],
    queryFn: ({ signal }) =>
      ask<Page[]>(`/guide?query=${encodeURIComponent(query)}`, { signal }),
    placeholderData: (before) => before,
  });
}

/** The product guide: the same pages as on the documentation site. */
export function Guide() {
  const { search } = useNavigation();
  const [sought, setSought] = React.useState("");
  const query = sought.trim();
  const { data: pages, error } = usePages("");
  const { data: found } = usePages(query);
  const article = React.useRef<HTMLElement>(null);
  const at = search.get("at");
  const place = pages?.findIndex((p) => p.slug === search.get("page")) ?? -1;
  const index = Math.max(place, 0);
  const page = pages?.[index];
  // biome-ignore lint/correctness/useExhaustiveDependencies: another page begins at its top, or at the heading asked for
  React.useEffect(() => {
    const to = at ? document.getElementById(at) : null;
    if (to) to.scrollIntoView();
    else if (article.current) article.current.scrollTop = 0;
  }, [page?.slug, at]);
  if (error)
    return <p className="p-6 text-sm text-destructive">{error.message}</p>;
  return (
    <div className="flex h-full">
      <nav
        aria-label="Guide"
        className="flex w-64 shrink-0 flex-col gap-2 border-r bg-card p-3"
      >
        <Input
          type="search"
          aria-label="Search the guide"
          placeholder="Search the guide"
          value={sought}
          onChange={(e) => setSought(e.target.value)}
        />
        <div className="overflow-y-auto">
          {query ? (
            <Found pages={found ?? []} />
          ) : (
            <Menu pages={pages ?? []} current={page} />
          )}
        </div>
      </nav>
      <article ref={article} className="min-w-0 grow overflow-y-auto p-8">
        {page && pages ? (
          <div className="mx-auto flex max-w-5xl gap-10">
            <div className="min-w-0 max-w-3xl grow">
              <p className="text-xs font-medium text-link">{page.section}</p>
              <h1 className="mt-1 text-2xl font-semibold tracking-tight">
                {page.title}
              </h1>
              <p className="mt-1 mb-6 text-muted-foreground">{page.about}</p>
              <MarkdownText
                text={page.body}
                href={(to) => inGuide(to)}
                picture={(src, alt) => <Picture src={src} alt={alt} />}
              />
              <Around before={pages[index - 1]} after={pages[index + 1]} />
            </div>
            <Contents page={page} />
          </div>
        ) : null}
      </article>
    </div>
  );
}

const ITEM =
  "block rounded-md px-2 py-1.5 text-sm hover:bg-muted aria-[current=page]:bg-tint aria-[current=page]:font-medium aria-[current=page]:text-link";

function Menu({ pages, current }: { pages: Page[]; current?: Page }) {
  return [...Map.groupBy(pages, (p) => p.section)].map(([section, of]) => (
    <section key={section} aria-label={section} className="mb-3">
      <h2 className="px-2 py-1 text-xs font-semibold text-muted-foreground">
        {section}
      </h2>
      <ul>
        {of.map((p) => (
          <li key={p.slug}>
            <Link
              href={address(p.slug)}
              aria-current={p === current ? "page" : undefined}
              className={ITEM}
            >
              {p.title}
            </Link>
          </li>
        ))}
      </ul>
    </section>
  ));
}

/** The pages with the words, and the places in them. */
function Found({ pages }: { pages: Page[] }) {
  if (pages.length === 0)
    return (
      <p className="px-2 text-sm text-muted-foreground">
        No page has all of these words.
      </p>
    );
  return (
    <ul className="grid gap-2">
      {pages.map((p) => (
        <li key={p.slug}>
          <Link href={address(p.slug)} className={cn(ITEM, "font-medium")}>
            {p.title}
          </Link>
          <ul className="ml-2 border-l">
            {p.places.map((f) => (
              <li key={`${f.heading} ${f.line}`}>
                <Link
                  href={address(p.slug, f.heading)}
                  className="grid rounded-r-md px-2 py-1 text-xs hover:bg-muted"
                >
                  {f.heading ? (
                    <span className="font-medium">
                      {f.heading.replaceAll("`", "")}
                    </span>
                  ) : null}
                  <span className="line-clamp-2 break-words text-muted-foreground">
                    {f.line}
                  </span>
                </Link>
              </li>
            ))}
          </ul>
        </li>
      ))}
    </ul>
  );
}

/** What is on the page, beside it where there is room. */
function Contents({ page }: { page: Page }) {
  const all = headings(page.body);
  if (all.length < 2) return null;
  return (
    <nav
      aria-label="On this page"
      className="sticky top-0 hidden w-48 shrink-0 self-start text-sm xl:block"
    >
      <h2 className="mb-1 text-xs font-semibold text-muted-foreground">
        On this page
      </h2>
      <ul>
        {all.map((h) => (
          <li key={h.id}>
            <Link
              href={address(page.slug, h.title)}
              className="block py-1 text-muted-foreground hover:text-foreground"
            >
              {h.title}
            </Link>
          </li>
        ))}
      </ul>
    </nav>
  );
}

function Around({ before, after }: { before?: Page; after?: Page }) {
  const look = "rounded-lg border px-4 py-3 text-sm hover:bg-muted";
  return (
    <nav aria-label="Other pages" className="mt-10 grid grid-cols-2 gap-3">
      {before ? (
        <Link href={address(before.slug)} className={look}>
          <span className="block text-xs text-muted-foreground">Before</span>
          {before.title}
        </Link>
      ) : (
        <span />
      )}
      {after ? (
        <Link href={address(after.slug)} className={cn(look, "text-right")}>
          <span className="block text-xs text-muted-foreground">Next</span>
          {after.title}
        </Link>
      ) : null}
    </nav>
  );
}

/** One of the guide's own pictures, larger when it is chosen. */
function Picture({ src, alt }: { src: string; alt: string }) {
  if (!src.startsWith("/shots/")) return null;
  return (
    <Dialog>
      <DialogTrigger
        className="my-2 block w-full cursor-zoom-in"
        aria-label={`Larger: ${alt}`}
      >
        <img src={src} alt={alt} className="w-full rounded-lg border" />
      </DialogTrigger>
      <DialogContent
        aria-describedby={undefined}
        className="max-h-[95vh] w-fit max-w-[95vw] overflow-auto sm:max-w-[95vw]"
      >
        <DialogTitle className="pr-8 text-sm">{alt}</DialogTitle>
        <img src={src} alt="" className="max-w-full" />
      </DialogContent>
    </Dialog>
  );
}

/** The site's own pages, where Studio has them. The rest of the site is not
 * here. */
export function inGuide(to: string) {
  if (/^https?:/.test(to)) return to;
  const found = /(?:^|\/)(guide\/[\w-]+|quickstart)(?:#(.*))?$/.exec(to);
  if (!found) return null;
  return `/guide?page=${found[1]}${found[2] ? `&at=${found[2]}` : ""}`;
}
