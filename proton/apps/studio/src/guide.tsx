import { cn } from "@atom/ui/cn";
import { Input } from "@atom/ui/input";
import { MarkdownText } from "@atom/ui/markdown";
import { Link, useNavigation } from "@atom/ui/navigation";
import { useQuery } from "@tanstack/react-query";
import * as React from "react";
import { ask } from "./server";

type Page = { slug: string; title: string; body: string };

/** The product guide: the same pages as on the documentation site. */
export function Guide() {
  const { search } = useNavigation();
  const [sought, setSought] = React.useState("");
  const { data, error } = useQuery({
    queryKey: ["guide", sought],
    queryFn: ({ signal }) =>
      ask<Page[]>(`/guide?query=${encodeURIComponent(sought)}`, { signal }),
    placeholderData: (before) => before,
  });
  const article = React.useRef<HTMLElement>(null);
  const page =
    data?.find((p) => p.slug === search.get("page")) ?? data?.[0] ?? null;
  // biome-ignore lint/correctness/useExhaustiveDependencies: another page begins at its top
  React.useEffect(() => {
    article.current?.scrollTo(0, 0);
  }, [page?.slug]);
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
        <ul className="overflow-y-auto">
          {data?.map((p) => (
            <li key={p.slug}>
              <Link
                href={`/guide?page=${p.slug}`}
                aria-current={p === page ? "page" : undefined}
                className={cn(
                  "block rounded-md px-2 py-1.5 text-sm hover:bg-muted",
                  "aria-[current=page]:bg-tint aria-[current=page]:font-medium aria-[current=page]:text-link",
                )}
              >
                {p.title}
              </Link>
            </li>
          ))}
        </ul>
        {data?.length === 0 ? (
          <p className="px-2 text-sm text-muted-foreground">
            No page has all of these words.
          </p>
        ) : null}
      </nav>
      <article ref={article} className="min-w-0 grow overflow-y-auto p-8">
        {page ? (
          <div className="mx-auto max-w-3xl">
            <h1 className="mb-5 text-2xl font-semibold tracking-tight">
              {page.title}
            </h1>
            <MarkdownText text={page.body} href={(to) => inGuide(to)} />
          </div>
        ) : null}
      </article>
    </div>
  );
}

/** The site's own pages, where Studio has them. The rest of the site is not
 * here. */
export function inGuide(to: string) {
  if (/^https?:/.test(to)) return to;
  const page = /(?:^|\/)(guide\/[\w-]+|quickstart)(?:#.*)?$/.exec(to)?.[1];
  return page ? `/guide?page=${page}` : null;
}
