import { Link, useNavigation } from "@atom/ui/navigation";

/** A view's name on its tab, and the longer one it goes by, if any. */
type ViewsOf = Record<string, { label: string; title?: string }>;

/** The one of a tab's views that the address names, or its first. */
export function useView<T extends ViewsOf>(views: T): T[keyof T] {
  const { search } = useNavigation();
  const name = search.get("view") ?? "";
  return Object.hasOwn(views, name)
    ? views[name as keyof T]
    : (Object.values(views)[0] as T[keyof T]);
}

/** The views of a tab, to go from one to another. */
export function Views({
  label,
  path,
  views,
}: {
  label: string;
  path: string;
  views: ViewsOf;
}) {
  const current = useView(views);
  return (
    // In a narrow pane the views scroll sideways rather than wrap.
    <nav
      aria-label={label}
      className="flex min-w-0 gap-1 overflow-x-auto [scrollbar-width:none]"
    >
      {Object.entries(views).map(([name, v], i) => (
        <Link
          key={name}
          href={i === 0 ? path : `${path}?view=${name}`}
          aria-current={v === current ? "page" : undefined}
          title={v.title}
          className="shrink-0 rounded-md px-3 py-1.5 whitespace-nowrap text-sm font-medium text-muted-foreground hover:bg-muted aria-[current=page]:bg-tint aria-[current=page]:text-link"
        >
          {v.label}
        </Link>
      ))}
    </nav>
  );
}
