// Who may do what on Atom's own objects. The app's own rules are in access.cedar.
// `atom-admin` is the role of Atom's platform administrators.

// ---- The platform ----

// Only platform administrators start tenants. For an app where anyone who
// signs up may start one, and becomes its admin, add:
// permit (principal is Human, action == Action::"create_tenant", resource is Platform);

permit (principal, action in [Action::"create_tenant", Action::"manage_platform", Action::"read_platform", Action::"rotate_keys", Action::"check_access", Action::"provision_pki"], resource is Platform)
when { context.platform_roles.contains("atom-admin") };

// ---- The marketplace: its members see it, its admins run it ----

permit (principal, action == Action::"read", resource is Marketplace);

permit (principal, action in [Action::"update", Action::"manage_members", Action::"manage_access", Action::"check_access", Action::"provision_pki", Action::"call_endpoints"], resource is Marketplace)
when { principal in resource.admin };

permit (principal, action in [Action::"read", Action::"update", Action::"delete", Action::"manage_members", Action::"manage_access", Action::"check_access", Action::"provision_pki", Action::"call_endpoints"], resource is Marketplace)
when { context.platform_roles.contains("atom-admin") };

// ---- Callers: each sees itself and manages its own credentials; admins
// manage those of their tenant's machines ----

permit (principal, action in [Action::"read", Action::"manage_credentials"], resource is Human)
when { resource == principal };

// Not a person's credentials: with them an admin could sign in as that person.
permit (principal, action in [Action::"read", Action::"update", Action::"delete", Action::"manage_access"], resource is Human)
when { (resource has tenant && principal in resource.tenant.admin) || context.platform_roles.contains("atom-admin") };

permit (principal, action == Action::"manage_credentials", resource is Human)
when { context.platform_roles.contains("atom-admin") };

permit (principal, action in [Action::"read", Action::"manage_credentials"], resource is Device)
when { resource == principal };

permit (principal, action in [Action::"read", Action::"update", Action::"delete", Action::"manage_credentials", Action::"manage_access"], resource is Device)
when { (resource has tenant && principal in resource.tenant.admin) || context.platform_roles.contains("atom-admin") };

permit (principal, action in [Action::"read", Action::"manage_credentials"], resource is ServiceAccount)
when { resource == principal };

permit (principal, action in [Action::"read", Action::"update", Action::"delete", Action::"manage_credentials", Action::"manage_access"], resource is ServiceAccount)
when { (resource has tenant && principal in resource.tenant.admin) || context.platform_roles.contains("atom-admin") };

permit (principal, action in [Action::"read", Action::"manage_credentials"], resource is Workload)
when { resource == principal };

permit (principal, action in [Action::"read", Action::"update", Action::"delete", Action::"manage_credentials", Action::"manage_access"], resource is Workload)
when { (resource has tenant && principal in resource.tenant.admin) || context.platform_roles.contains("atom-admin") };

permit (principal, action in [Action::"read", Action::"manage_credentials"], resource is Application)
when { resource == principal };

permit (principal, action in [Action::"read", Action::"update", Action::"delete", Action::"manage_credentials", Action::"manage_access"], resource is Application)
when { (resource has tenant && principal in resource.tenant.admin) || context.platform_roles.contains("atom-admin") };

permit (principal, action in [Action::"read", Action::"manage_credentials"], resource is Agent)
when { resource == principal };

permit (principal, action in [Action::"read", Action::"update", Action::"delete", Action::"manage_credentials", Action::"manage_access"], resource is Agent)
when { (resource has tenant && principal in resource.tenant.admin) || context.platform_roles.contains("atom-admin") };

// ---- Files: members read them, admins replace and remove them ----

permit (principal, action == Action::"read", resource is File)
when { resource has tenant };

permit (principal, action in [Action::"read", Action::"update", Action::"delete", Action::"manage_access"], resource is File)
when { (resource has tenant && principal in resource.tenant.admin) || context.platform_roles.contains("atom-admin") };
