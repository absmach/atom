"use client";

import { listQuery, RecordsProvider, useRecords } from "@atom/records/client";
import { type AppModel, fieldLabel } from "@atom/records/model";
import { Alert, AlertDescription, AlertTitle } from "@atom/ui/alert";
import { Card, CardContent, CardHeader } from "@atom/ui/card";
import { Link } from "@atom/ui/navigation";
import { Skeleton } from "@atom/ui/skeleton";
import { useQuery } from "@tanstack/react-query";
import { AlertTriangle, ArrowRight } from "lucide-react";
import type * as React from "react";
import { useApp } from "@/components/app-data/use-app";
import { useTenant } from "@/components/app-shell/tenant-provider";
import {
  AUDIT_LOGS_QUERY,
  type AuditLogItem,
} from "@/components/audit/audit-logs";
import { DisplayTimeCell } from "@/components/display-time";
import { LoadProblem } from "@/components/load-problem";
import { ChooseTenant } from "@/components/tenants/choose-tenant";
import { graphqlClient } from "@/lib/graphql/client";
import { listJobs } from "@/lib/jobs";
import { useNameMap } from "@/lib/reconcile/use-name-map";
import { tenantQueryValue } from "@/lib/tenant/context";

const KINDS = [
  ["human", "People"],
  ["device", "Devices"],
  ["service", "Services"],
  ["workload", "Workloads"],
  ["application", "Applications"],
] as const;
const RECENT = 6;

const COUNTS_QUERY = `
  query HomeCounts {
    ${KINDS.map(([kind]) => `${kind}: entities(kind: ${kind}, limit: 1, offset: 0) { total }`).join("\n    ")}
  }
`;

const ATTENTION_QUERY = `
  query HomeAttention {
    systemStatus { signingKeyState { plaintextCount } }
    expiringCredentials(days: 30, limit: 50, offset: 0) { id }
  }
`;

export function Home() {
  return (
    <div className="grid gap-8">
      <Attention />
      <Records />
      <Callers />
      <Activity />
    </div>
  );
}

function Section({
  title,
  children,
}: {
  title: string;
  children: React.ReactNode;
}) {
  return (
    <section className="grid animate-arrive gap-3">
      <h2 className="text-base font-semibold tracking-tight">{title}</h2>
      {children}
    </section>
  );
}

const Tiles = ({ children }: { children: React.ReactNode }) => (
  <div className="grid gap-3 sm:grid-cols-2 lg:grid-cols-3 xl:grid-cols-4">
    {children}
  </div>
);

function Tile({
  label,
  count,
  href,
}: {
  label: string;
  count?: number;
  href: string;
}) {
  return (
    <Link href={href} className="group rounded-xl">
      <Card
        size="sm"
        className="gap-1 transition-colors group-hover:border-input"
      >
        <CardHeader className="text-sm text-muted-foreground">
          {label}
        </CardHeader>
        <CardContent className="flex items-center justify-between">
          <span className="text-2xl font-semibold tabular-nums">
            {count === undefined ? (
              <Skeleton className="h-8 w-12" />
            ) : (
              count.toLocaleString("en")
            )}
          </span>
          <ArrowRight className="size-4 text-muted-foreground opacity-0 transition-opacity group-hover:opacity-100" />
        </CardContent>
      </Card>
    </Link>
  );
}

/** What someone should look at. Nothing when there is nothing, or for whoever
 * does not manage the platform. */
function Attention() {
  const { data } = useQuery({
    queryKey: ["home", "attention"],
    queryFn: ({ signal }) =>
      graphqlClient<{
        systemStatus: { signingKeyState: { plaintextCount: number } | null };
        expiringCredentials: unknown[];
      }>({ query: ATTENTION_QUERY, signal }),
    retry: false,
  });
  const jobs = useQuery({
    queryKey: ["home", "failed-jobs"],
    queryFn: ({ signal }) => listJobs({ failed: true, limit: 100 }, signal),
    retry: false,
  });
  const failed = jobs.data?.length ?? 0;
  const expiring = data?.expiringCredentials.length ?? 0;
  const plain = data?.systemStatus.signingKeyState?.plaintextCount ?? 0;
  const all = [
    [
      failed,
      failed === 1
        ? "1 job failed"
        : `${failed}${failed === 100 ? " or more" : ""} jobs failed`,
      "/operations/jobs",
    ],
    [
      expiring,
      expiring === 1
        ? "1 credential expires within 30 days"
        : `${expiring} credentials expire within 30 days`,
      "/entities",
    ],
    [
      plain,
      plain === 1
        ? "1 signing key is kept unencrypted"
        : `${plain} signing keys are kept unencrypted`,
      "/operations/signing-keys",
    ],
  ] as const;
  const some = all.filter(([count]) => count > 0);
  if (some.length === 0) return null;
  return (
    <Alert>
      <AlertTriangle className="text-warning" />
      <AlertTitle>Needs attention</AlertTitle>
      <AlertDescription>
        {some.map(([, says, href]) => (
          <Link key={href} href={href}>
            {says}
          </Link>
        ))}
      </AlertDescription>
    </Alert>
  );
}

function Records() {
  const { client, tenantId, error, own } = useApp();
  if (error) return <LoadProblem what="the app's data" error={error} />;
  // Atom may run without an app.
  if (own?.length === 0) return null;
  const inTenant = own?.some((m) => m.in_tenant) && !tenantId;
  return (
    <Section title="Data">
      {inTenant ? (
        <ChooseTenant />
      ) : (
        <RecordsProvider value={client}>
          <Tiles>
            {own?.map((m) => <Model key={m.name} model={m} />) ?? (
              <Skeleton className="h-24" />
            )}
          </Tiles>
        </RecordsProvider>
      )}
    </Section>
  );
}

function Model({ model }: { model: AppModel }) {
  const { data } = useQuery(listQuery(useRecords(), model.name, { limit: 1 }));
  return (
    <Tile
      label={fieldLabel(model.name)}
      count={data?.total}
      href={`/data?model=${encodeURIComponent(model.name)}`}
    />
  );
}

/** Who can sign in. A kind that nobody is of is left out. */
function Callers() {
  const { data } = useQuery({
    queryKey: ["home", "callers"],
    queryFn: ({ signal }) =>
      graphqlClient<Record<string, { total: number }>>({
        query: COUNTS_QUERY,
        signal,
      }),
    retry: false,
  });
  if (!data) return null;
  return (
    <Section title="People">
      <Tiles>
        {KINDS.filter(([kind]) => kind === "human" || data[kind].total > 0).map(
          ([kind, label]) => (
            <Tile
              key={kind}
              label={label}
              count={data[kind].total}
              href="/entities"
            />
          ),
        )}
      </Tiles>
    </Section>
  );
}

function Activity() {
  const tenantId = tenantQueryValue(useTenant().selection) ?? undefined;
  const { data } = useQuery({
    queryKey: ["home", "activity", tenantId],
    queryFn: ({ signal }) =>
      graphqlClient<{ auditLogs: { items: AuditLogItem[] } }>({
        query: AUDIT_LOGS_QUERY,
        variables: { limit: RECENT, offset: 0, tenantId },
        signal,
      }),
    retry: false,
  });
  const items = data?.auditLogs.items ?? [];
  const names = useNameMap({
    entityIds: items.flatMap((i) => i.actorEntityId ?? []),
  });
  if (items.length === 0) return null;
  return (
    <Section title="Latest activity">
      <Card size="sm">
        <ul className="divide-y">
          {items.map((i) => (
            <li
              key={i.id}
              className="flex items-baseline gap-3 px-4 py-2 text-sm"
            >
              <span className="min-w-0 grow truncate">
                <span className="font-medium">
                  {(i.actorEntityId && names.get(i.actorEntityId)) || "Atom"}
                </span>{" "}
                <span className="text-muted-foreground">
                  {i.event.replace(/[._]/g, " ")}
                  {i.outcome === "deny" ? ", refused" : ""}
                </span>
              </span>
              <span className="shrink-0 text-xs text-muted-foreground">
                <DisplayTimeCell time={i.createdAt} />
              </span>
            </li>
          ))}
        </ul>
        <Link href="/audit" className="px-4 text-sm text-link hover:underline">
          All activity
        </Link>
      </Card>
    </Section>
  );
}
