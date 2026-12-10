"use client";

import { useQuery } from "@tanstack/react-query";
import {
  AlertTriangle,
  Braces,
  Building2,
  Clock,
  Database,
  Fingerprint,
  Gauge,
  KeyRound,
  ScrollText,
  ShieldAlert,
  ShieldX,
} from "lucide-react";
import Link from "next/link";
import { useTenant } from "@/components/app-shell/tenant-provider";
import {
  type ChartDatum,
  EntityKindDonut,
  RiskBars,
} from "@/components/dashboard/dashboard-charts";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@/components/ui/card";
import { Skeleton } from "@/components/ui/skeleton";
import { graphqlClient, isForbiddenError } from "@/lib/graphql/client";
import { GLOBAL_TENANT } from "@/lib/tenant/context";

type Count = {
  total: number;
};

type CoreSummaryResponse = {
  tenants: Count;
  tenantsActive: Count;
  tenantsInactive: Count;
  tenantsFrozen: Count;
  entities: Count;
  entitiesActive: Count;
  entitiesInactive: Count;
};

type ControlPlaneSummaryResponse = {
  profiles: Count;
  profilesActive: Count;
  profilesDisabled: Count;
  auditLogs: Count;
};

type EntityBreakdownResponse = {
  humans: Count;
  devices: Count;
  services: Count;
  workloads: Count;
  applications: Count;
};

type RiskResponse = {
  expiringCredentials: unknown[];
  authzDenied: Count;
};

type PostureResponse = {
  authzAllowed: Count;
  authzDenied: Count;
};

type ProductionPostureResponse = {
  systemStatus: {
    dbPool: {
      maxConnections: number;
      size: number;
      idle: number;
    };
    signingKeyState: {
      plaintextCount: number;
      plaintextAllowed: boolean;
    } | null;
    auditRetention: {
      enabled: boolean;
      days: number;
    };
    rateLimits: {
      enabled: boolean;
    };
  };
  expiringCredentials: unknown[];
  authzDenied: Count;
};

const CORE_SUMMARY_QUERY = `
  query DashboardCoreSummary {
    tenants(limit: 1, offset: 0) { total }
    tenantsActive: tenants(status: active, limit: 1, offset: 0) { total }
    tenantsInactive: tenants(status: inactive, limit: 1, offset: 0) { total }
    tenantsFrozen: tenants(status: frozen, limit: 1, offset: 0) { total }
    entities(limit: 1, offset: 0) { total }
    entitiesActive: entities(status: active, limit: 1, offset: 0) { total }
    entitiesInactive: entities(status: inactive, limit: 1, offset: 0) { total }
  }
`;

const CONTROL_PLANE_SUMMARY_QUERY = `
  query DashboardControlPlaneSummary {
    profiles(limit: 1, offset: 0) { total }
    profilesActive: profiles(status: "active", limit: 1, offset: 0) { total }
    profilesDisabled: profiles(status: "disabled", limit: 1, offset: 0) { total }
    auditLogs(limit: 1, offset: 0) { total }
  }
`;

const ENTITY_BREAKDOWN_QUERY = `
  query DashboardEntityBreakdown {
    humans: entities(kind: human, limit: 1, offset: 0) { total }
    devices: entities(kind: device, limit: 1, offset: 0) { total }
    services: entities(kind: service, limit: 1, offset: 0) { total }
    workloads: entities(kind: workload, limit: 1, offset: 0) { total }
    applications: entities(kind: application, limit: 1, offset: 0) { total }
  }
`;

const RISK_QUERY = `
  query DashboardRisk {
    expiringCredentials(days: 30, limit: 50, offset: 0) { id }
    authzDenied: auditLogs(event: "authz.check", outcome: deny, limit: 1, offset: 0) { total }
  }
`;

const POSTURE_QUERY = `
  query DashboardPosture {
    authzAllowed: auditLogs(event: "authz.check", outcome: allow, limit: 1, offset: 0) { total }
    authzDenied: auditLogs(event: "authz.check", outcome: deny, limit: 1, offset: 0) { total }
  }
`;

const PRODUCTION_POSTURE_QUERY = `
  query DashboardProductionPosture {
    systemStatus {
      dbPool { maxConnections size idle }
      signingKeyState { plaintextCount plaintextAllowed }
      auditRetention { enabled days }
      rateLimits { enabled }
    }
    expiringCredentials(days: 30, limit: 50, offset: 0) { id }
    authzDenied: auditLogs(event: "authz.check", outcome: deny, limit: 1, offset: 0) { total }
  }
`;

const ENTITY_KIND_COLORS = [
  "oklch(0.72 0.15 164)", // human    – green (on-theme)
  "oklch(0.70 0.14 220)", // device   – blue
  "oklch(0.68 0.13 290)", // service  – purple
  "oklch(0.74 0.15 55)", // workload – amber
  "oklch(0.71 0.14 195)", // application – teal
];
const SUMMARY_SKELETONS = [
  "health",
  "entities",
  "tenants",
  "audit",
  "credentials",
];
const TABLE_SKELETONS = ["row-1", "row-2", "row-3", "row-4", "row-5"];
const COMPACT_SKELETONS = ["metric-1", "metric-2", "metric-3", "metric-4"];

export function DashboardOverview() {
  return (
    <div className="grid gap-6">
      <SummaryCards />
      <ProductionPostureCards />

      <section className="grid gap-4 xl:grid-cols-3">
        <EntityMixCard />
        <RiskCard />
        <PostureCard />
      </section>
    </div>
  );
}

function ProductionPostureCards() {
  const query = useQuery({
    queryKey: ["dashboard", "production-posture"],
    queryFn: ({ signal }) =>
      graphqlClient<ProductionPostureResponse>({
        query: PRODUCTION_POSTURE_QUERY,
        signal,
      }),
  });

  if (query.isLoading) {
    return (
      <section className="grid gap-3 sm:grid-cols-2 xl:grid-cols-3">
        {["db", "keys", "audit", "rate", "credentials", "denies"].map(
          (item) => (
            <Card key={item}>
              <CardHeader className="pb-2">
                <Skeleton className="h-4 w-28" />
                <Skeleton className="mt-3 h-7 w-20" />
              </CardHeader>
            </Card>
          ),
        )}
      </section>
    );
  }

  if (query.error) {
    return (
      <WidgetError
        error={query.error}
        title="Production posture is unavailable"
      />
    );
  }

  const cards = buildProductionPostureCards(query.data);

  return (
    <section className="grid gap-3 sm:grid-cols-2 xl:grid-cols-3">
      {cards.map((card) => (
        <Card key={card.label}>
          <CardHeader className="pb-2">
            <CardDescription className="flex items-center justify-between gap-2">
              <span className="flex items-center gap-2">
                <card.icon className="size-4" />
                {card.label}
              </span>
              <Badge variant={card.risk ? "destructive" : "secondary"}>
                {card.status}
              </Badge>
            </CardDescription>
            <CardTitle className="text-xl tabular-nums">{card.value}</CardTitle>
          </CardHeader>
          <CardContent className="text-sm text-muted-foreground">
            {card.description}
          </CardContent>
        </Card>
      ))}
    </section>
  );
}

function SummaryCards() {
  const { selection } = useTenant();
  const isGlobal = selection.id === GLOBAL_TENANT;

  const coreQuery = useQuery({
    queryKey: ["dashboard", "core-summary"],
    queryFn: ({ signal }) =>
      graphqlClient<CoreSummaryResponse>({
        query: CORE_SUMMARY_QUERY,
        signal,
      }),
  });
  const controlPlaneQuery = useQuery({
    queryKey: ["dashboard", "control-plane-summary"],
    queryFn: ({ signal }) =>
      graphqlClient<ControlPlaneSummaryResponse>({
        query: CONTROL_PLANE_SUMMARY_QUERY,
        signal,
      }),
  });

  if (coreQuery.isLoading) {
    const skeletonCount = isGlobal ? 4 : 3;
    return (
      <section className="grid gap-3 sm:grid-cols-2 xl:grid-cols-4">
        {SUMMARY_SKELETONS.slice(0, skeletonCount).map((id) => (
          <Card key={id}>
            <CardHeader className="pb-2">
              <Skeleton className="h-4 w-28" />
              <Skeleton className="mt-3 h-8 w-20" />
            </CardHeader>
            <CardContent>
              <Skeleton className="h-4 w-full" />
            </CardContent>
          </Card>
        ))}
      </section>
    );
  }

  if (coreQuery.error) {
    return (
      <WidgetError
        error={coreQuery.error}
        title="Summary data is unavailable"
      />
    );
  }

  const cards = buildSummaryCards(
    coreQuery.data,
    isGlobal,
    controlPlaneQuery.data,
  );

  return (
    <div className="grid gap-3">
      <section className="grid gap-3 sm:grid-cols-2 xl:grid-cols-4">
        {cards.map((card) => (
          <Link key={card.label} href={card.href}>
            <Card className="h-full transition-colors hover:bg-accent/50">
              <CardHeader className="pb-2">
                <CardDescription className="flex items-center justify-between gap-2">
                  <span>{card.label}</span>
                  <card.icon className="size-4 text-muted-foreground" />
                </CardDescription>
                <CardTitle className="text-2xl tabular-nums">
                  {formatNumber(card.value)}
                </CardTitle>
              </CardHeader>
              <CardContent className="text-sm text-muted-foreground">
                {card.status ? (
                  <div className="flex flex-wrap gap-1.5">
                    {card.status.map((s) => (
                      <span
                        key={s.label}
                        className={`inline-flex items-center gap-1 rounded px-1.5 py-0.5 text-xs font-medium tabular-nums ${
                          s.label === "active"
                            ? "bg-green-500/15 text-green-700 dark:text-green-400"
                            : "bg-red-500/15 text-red-700 dark:text-red-400"
                        }`}
                      >
                        {formatNumber(s.value)} {s.label}
                      </span>
                    ))}
                  </div>
                ) : (
                  card.description
                )}
              </CardContent>
            </Card>
          </Link>
        ))}
      </section>
      {controlPlaneQuery.error ? (
        <WidgetError
          error={controlPlaneQuery.error}
          title="Control-plane summary is unavailable"
        />
      ) : null}
    </div>
  );
}

function EntityMixCard() {
  const query = useQuery({
    queryKey: ["dashboard", "entity-breakdown"],
    queryFn: ({ signal }) =>
      graphqlClient<EntityBreakdownResponse>({
        query: ENTITY_BREAKDOWN_QUERY,
        signal,
      }),
  });

  const entityKindData = buildEntityKindData(query.data);

  return (
    <Card>
      <CardHeader>
        <CardTitle>Entity Mix</CardTitle>
        <CardDescription>
          Breakdown of principals by entity kind.
        </CardDescription>
      </CardHeader>
      <CardContent>
        <WidgetBody query={query} skeleton="chart">
          <EntityKindDonut data={entityKindData} />
          <MetricList data={entityKindData} />
        </WidgetBody>
      </CardContent>
    </Card>
  );
}

function RiskCard() {
  const query = useQuery({
    queryKey: ["dashboard", "risk"],
    queryFn: ({ signal }) =>
      graphqlClient<RiskResponse>({ query: RISK_QUERY, signal }),
  });

  return (
    <Card>
      <CardHeader>
        <CardTitle>Attention Needed</CardTitle>
        <CardDescription>
          Guardrail and hygiene checks already exposed by Atom.
        </CardDescription>
      </CardHeader>
      <CardContent>
        <WidgetBody query={query} skeleton="chart">
          <RiskBars data={buildRiskData(query.data)} />
        </WidgetBody>
      </CardContent>
    </Card>
  );
}

function PostureCard() {
  const query = useQuery({
    queryKey: ["dashboard", "posture"],
    queryFn: ({ signal }) =>
      graphqlClient<PostureResponse>({ query: POSTURE_QUERY, signal }),
  });

  return (
    <Card>
      <CardHeader>
        <CardTitle>Authorization Posture</CardTitle>
        <CardDescription>
          Authorization decisions recorded in the audit log.
        </CardDescription>
      </CardHeader>
      <CardContent>
        <WidgetBody query={query} skeleton="compact">
          <div className="grid gap-4">
            <div className="grid grid-cols-2 gap-3">
              <MiniMetric
                label="Authorization allowed"
                value={query.data?.authzAllowed.total ?? 0}
              />
              <MiniMetric
                label="Authorization denied"
                value={query.data?.authzDenied.total ?? 0}
              />
            </div>
          </div>
        </WidgetBody>
      </CardContent>
    </Card>
  );
}

function WidgetBody({
  children,
  query,
  skeleton,
}: {
  children: React.ReactNode;
  query: { isLoading: boolean; error: Error | null };
  skeleton: "chart" | "compact" | "table";
}) {
  if (query.isLoading) {
    return <WidgetSkeleton variant={skeleton} />;
  }

  if (query.error) {
    return <InlineError error={query.error} />;
  }

  return children;
}

function WidgetSkeleton({
  variant,
}: {
  variant: "chart" | "compact" | "table";
}) {
  if (variant === "table") {
    return (
      <div className="grid gap-3">
        {TABLE_SKELETONS.map((item) => (
          <Skeleton key={item} className="h-9 w-full" />
        ))}
      </div>
    );
  }

  if (variant === "compact") {
    return (
      <div className="grid gap-3">
        <div className="grid grid-cols-2 gap-3">
          {COMPACT_SKELETONS.map((item) => (
            <Skeleton key={item} className="h-20 w-full" />
          ))}
        </div>
        <Skeleton className="h-8 w-full" />
      </div>
    );
  }

  return (
    <div className="grid gap-3">
      <Skeleton className="h-72 w-full" />
      <div className="grid gap-2 sm:grid-cols-2">
        <Skeleton className="h-5 w-full" />
        <Skeleton className="h-5 w-full" />
      </div>
    </div>
  );
}

function WidgetError({ error, title }: { error: Error; title: string }) {
  if (isForbiddenError(error)) {
    return (
      <AccessDeniedAlert description="This session does not have permission to read this dashboard data." />
    );
  }

  return (
    <Alert variant="destructive">
      <AlertTriangle />
      <AlertTitle>{title}</AlertTitle>
      <AlertDescription>{error.message}</AlertDescription>
    </Alert>
  );
}

function InlineError({ error }: { error: Error }) {
  if (isForbiddenError(error)) {
    return (
      <AccessDeniedAlert description="This session does not have permission to read this widget." />
    );
  }

  return (
    <Alert variant="destructive">
      <AlertTriangle />
      <AlertTitle>Widget failed to load</AlertTitle>
      <AlertDescription>{error.message}</AlertDescription>
    </Alert>
  );
}

function AccessDeniedAlert({ description }: { description: string }) {
  return (
    <Alert variant="destructive">
      <ShieldX />
      <AlertTitle>Access denied</AlertTitle>
      <AlertDescription>{description}</AlertDescription>
    </Alert>
  );
}

type CardDef = {
  label: string;
  value: number;
  href: string;
  icon: React.ComponentType<{ className?: string }>;
  status: Array<{ label: string; value: number }> | null;
  description: string | null;
};

function buildSummaryCards(
  data: CoreSummaryResponse | undefined,
  isGlobal: boolean,
  controlPlane: ControlPlaneSummaryResponse | undefined,
): CardDef[] {
  const cards: CardDef[] = [];

  if (isGlobal) {
    cards.push({
      label: "Tenants",
      value: data?.tenants.total ?? 0,
      href: "/tenants",
      icon: Building2,
      status: [
        { label: "active", value: data?.tenantsActive.total ?? 0 },
        { label: "inactive", value: data?.tenantsInactive.total ?? 0 },
        { label: "frozen", value: data?.tenantsFrozen.total ?? 0 },
      ],
      description: null,
    });
  }

  cards.push({
    label: "Entities",
    value: data?.entities.total ?? 0,
    href: "/entities",
    icon: Fingerprint,
    status: [
      { label: "active", value: data?.entitiesActive.total ?? 0 },
      { label: "disabled", value: data?.entitiesInactive.total ?? 0 },
    ],
    description: null,
  });

  if (controlPlane) {
    cards.push(
      {
        label: "Profiles",
        value: controlPlane.profiles.total,
        href: "/profiles",
        icon: Braces,
        status: [
          { label: "active", value: controlPlane.profilesActive.total },
          { label: "inactive", value: controlPlane.profilesDisabled.total },
        ],
        description: null,
      },
      {
        label: "Audit Events",
        value: controlPlane.auditLogs.total,
        href: "/audit",
        icon: ScrollText,
        status: null,
        description: "Total events visible to this session.",
      },
    );
  }

  return cards;
}

function buildEntityKindData(
  data: EntityBreakdownResponse | undefined,
): ChartDatum[] {
  const rows = [
    ["human", "Humans", data?.humans.total ?? 0],
    ["device", "Devices", data?.devices.total ?? 0],
    ["service", "Services", data?.services.total ?? 0],
    ["workload", "Workloads", data?.workloads.total ?? 0],
    ["application", "Applications", data?.applications.total ?? 0],
  ] as const;

  return rows.map(([, label, value], index) => ({
    label,
    value,
    fill: ENTITY_KIND_COLORS[index],
  }));
}

function buildRiskData(data: RiskResponse | undefined): ChartDatum[] {
  return [
    {
      label: "Expiring credentials",
      value: data?.expiringCredentials.length ?? 0,
    },
    { label: "Authorization denied", value: data?.authzDenied.total ?? 0 },
  ];
}

function buildProductionPostureCards(
  data: ProductionPostureResponse | undefined,
) {
  const pool = data?.systemStatus.dbPool;
  const activeConnections = Math.max(0, (pool?.size ?? 0) - (pool?.idle ?? 0));
  const poolPressure =
    pool?.maxConnections && pool.maxConnections > 0
      ? Math.round((activeConnections / pool.maxConnections) * 100)
      : 0;
  const plaintextCount =
    data?.systemStatus.signingKeyState?.plaintextCount ?? 0;
  const plaintextAllowed =
    data?.systemStatus.signingKeyState?.plaintextAllowed ?? false;
  const auditEnabled = data?.systemStatus.auditRetention.enabled ?? false;
  const rateLimitsEnabled = data?.systemStatus.rateLimits.enabled ?? false;
  const expiringCredentials = data?.expiringCredentials.length ?? 0;
  const denied = data?.authzDenied.total ?? 0;

  return [
    {
      label: "DB pool pressure",
      value: `${poolPressure}%`,
      status: poolPressure >= 80 ? "high" : "ok",
      risk: poolPressure >= 80,
      description: `${activeConnections} active of ${pool?.maxConnections ?? 0} max connections.`,
      icon: Database,
    },
    {
      label: "Signing key risk",
      value: formatNumber(plaintextCount),
      status: plaintextCount > 0 || plaintextAllowed ? "review" : "ok",
      risk: plaintextCount > 0 || plaintextAllowed,
      description: plaintextAllowed
        ? "Plaintext fallback is enabled."
        : "Plaintext signing key rows.",
      icon: KeyRound,
    },
    {
      label: "Audit retention",
      value: `${data?.systemStatus.auditRetention.days ?? 0}d`,
      status: auditEnabled ? "on" : "off",
      risk: !auditEnabled,
      description: "Configured retention window.",
      icon: Clock,
    },
    {
      label: "Rate limits",
      value: rateLimitsEnabled ? "On" : "Off",
      status: rateLimitsEnabled ? "on" : "off",
      risk: !rateLimitsEnabled,
      description: "HTTP abuse controls.",
      icon: Gauge,
    },
    {
      label: "Expiring credentials",
      value: formatNumber(expiringCredentials),
      status: expiringCredentials > 0 ? "review" : "ok",
      risk: expiringCredentials > 0,
      description: "Credentials expiring within 30 days.",
      icon: ShieldAlert,
    },
    {
      label: "Recent authorization denies",
      value: formatNumber(denied),
      status: denied > 0 ? "watch" : "ok",
      risk: false,
      description: "Visible deny decisions in audit logs.",
      icon: AlertTriangle,
    },
  ];
}

function MetricList({ data }: { data: ChartDatum[] }) {
  return (
    <div className="mt-4 grid gap-2 sm:grid-cols-2">
      {data.map((item) => (
        <div
          key={item.label}
          className="flex items-center justify-between gap-2"
        >
          <span className="truncate text-sm text-muted-foreground">
            {item.label}
          </span>
          <span className="font-mono text-sm tabular-nums">
            {formatNumber(item.value)}
          </span>
        </div>
      ))}
    </div>
  );
}

function MiniMetric({ label, value }: { label: string; value: number }) {
  return (
    <div className="rounded-md border p-3">
      <div className="text-xs text-muted-foreground">{label}</div>
      <div className="mt-1 text-xl font-semibold tabular-nums">
        {formatNumber(value)}
      </div>
    </div>
  );
}

function formatNumber(value: number) {
  return new Intl.NumberFormat("en").format(value);
}
