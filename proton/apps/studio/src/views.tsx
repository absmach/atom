import { Link, useNavigation } from "@atom/ui/navigation";

type ViewsOf = Record<string, { label: string }>;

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
    <nav aria-label={label} className="flex flex-wrap gap-1">
      {Object.entries(views).map(([name, v], i) => (
        <Link
          key={name}
          href={i === 0 ? path : `${path}?view=${name}`}
          aria-current={v === current ? "page" : undefined}
          className="rounded-md px-3 py-1.5 text-sm font-medium text-muted-foreground hover:bg-muted aria-[current=page]:bg-tint aria-[current=page]:text-link"
        >
          {v.label}
        </Link>
      ))}
    </nav>
  );
}
