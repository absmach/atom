import Link from 'next/link';
import styles from './architecture.module.css';

const stages = [
  ['01', 'Define the app', [
    ['Studio, CLI or coding agent', 'Edit the same project files. Coding agents use Proton’s local MCP tools.', 'agents'],
    ['Cedar schema & policies', 'Describe records, relationships and who can act on them.', 'policies'],
    ['Proton compiler', 'Check the model, test examples, prove properties and generate migrations.', 'verification'],
  ]],
  ['02', 'Serve a request', [
    ['REST · GraphQL · MCP', 'Apps and agents call the same operations. Runtime integrations also use gRPC.', 'operations'],
    ['Atom runtime', 'Authenticate the caller. Resolve the tenant, current roles, grants and token scope.', 'tenants'],
    ['Authorized SQL', 'Proton turns the rules and request into a plan. The database filters rows and fields.', 'database'],
  ]],
  ['03', 'Commit the work', [
    ['PostgreSQL or SQLite', 'An operation commits its record changes, scheduled jobs and enabled outbox events together. A failed operation rolls back.', 'code'],
  ]],
  ['04', 'Run background work', [
    ['Atom jobs', 'After a write or on a schedule, Atom runs an operation or function under a service role.', 'jobs'],
    ['Your workers', 'A server claims a job over REST, renews its claim and reports completion or failure.', 'workers'],
    ['Event subscribers', 'The outbox publisher delivers committed events to the configured destination.', 'integrations'],
  ]],
] as const;

export function Architecture() {
  return (
    <figure className={`not-prose ${styles.map}`} aria-label="How an Atom app runs">
      {stages.map(([number, title, nodes]) => (
        <div key={number} className={styles.stage}>
          <div className={styles.title}><span>{number}</span>{title}</div>
          <div className={styles.nodes}>
            {nodes.map(([name, detail, page]) => (
              <Link href={`/guide/${page}`} key={page}>
                <strong>{name} <span aria-hidden="true">→</span></strong>
                {detail}
              </Link>
            ))}
          </div>
        </div>
      ))}
    </figure>
  );
}
