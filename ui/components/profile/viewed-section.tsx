import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@atom/ui/card";
import { useQuery } from "@tanstack/react-query";
import { viewings } from "@/lib/auth/session";

/** When an administrator read as the caller; nothing when none did. */
export function ViewedSection() {
  const { data } = useQuery({
    queryKey: ["viewings"],
    queryFn: viewings,
    retry: false,
  });
  if (!data?.length) return null;
  return (
    <Card>
      <CardHeader>
        <CardTitle>Viewed as you</CardTitle>
        <CardDescription>
          When an administrator saw what you see. They could change nothing.
        </CardDescription>
      </CardHeader>
      <CardContent>
        <ul className="divide-y text-sm">
          {data.map((v) => (
            <li
              key={v.created_at + v.viewer_id}
              className="flex flex-wrap justify-between gap-x-4 py-2"
            >
              <span>
                <span className="font-medium">{v.viewer_name}</span>: {v.reason}
              </span>
              <time dateTime={v.created_at} className="text-muted-foreground">
                {new Date(v.created_at).toLocaleString()}
              </time>
            </li>
          ))}
        </ul>
      </CardContent>
    </Card>
  );
}
