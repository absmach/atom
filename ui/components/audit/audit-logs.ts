export const AUDIT_LOGS_QUERY = `
  query AuditLogs(
    $limit: Int
    $offset: Int
    $event: String
    $outcome: AuditOutcome
    $from: String
    $to: String
    $tenantId: ID
  ) {
    auditLogs(
      limit: $limit
      offset: $offset
      event: $event
      outcome: $outcome
      from: $from
      to: $to
      tenantId: $tenantId
    ) {
      total
      items {
        id
        event
        outcome
        actorEntityId
        tenantId
        targetKind
        targetId
        details
        createdAt
      }
    }
  }
`;

export type AuditLogItem = {
  id: string;
  event: string;
  outcome: string;
  actorEntityId: string | null;
  tenantId: string | null;
  targetKind: string | null;
  targetId: string | null;
  details: Record<string, unknown>;
  createdAt: string;
};
