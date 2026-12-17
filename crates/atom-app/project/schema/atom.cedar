// Who holds the tenant's `directory` role (its admins do) sees the people who
// belong to it, and every caller sees itself. Devices are for the tenant's
// admins, and for whoever an admin grants them to.

permit (principal, action == Action::"read", resource is Human)
when { resource has tenant && principal in resource.tenant.directory };

permit (principal, action == Action::"read", resource is Human)
when { resource == principal };

permit (principal, action == Action::"read", resource is Device)
when { resource has tenant && principal in resource.tenant.admin };

permit (principal, action == Action::"read", resource is Device)
when { resource == principal };

// Agents are for the tenant's admins too, and see themselves.

permit (principal, action == Action::"read", resource is Agent)
when { resource has tenant && principal in resource.tenant.admin };

permit (principal, action == Action::"read", resource is Agent)
when { resource == principal };

// Members see their tenant, whatever roles they hold, as Atom's membership
// has always let them: the tenant's guard admits only its members (and the
// platform roles a rule names).

permit (principal, action == Action::"read", resource is Tenant);

// Admins manage the tenant, its people and its devices.

permit (principal, action == Action::"update", resource is Tenant)
when { principal in resource.admin };

permit (principal, action == Action::"update", resource is Device)
when { resource has tenant && principal in resource.tenant.admin };

permit (principal, action == Action::"update", resource is Human)
when { resource has tenant && principal in resource.tenant.admin };

permit (principal, action == Action::"update", resource is Agent)
when { resource has tenant && principal in resource.tenant.admin };

permit (principal, action == Action::"update", resource is ServiceAccount)
when { resource has tenant && principal in resource.tenant.admin };

permit (principal, action == Action::"update", resource is Workload)
when { resource has tenant && principal in resource.tenant.admin };

permit (principal, action == Action::"update", resource is Application)
when { resource has tenant && principal in resource.tenant.admin };

// Admins remove the callers of their tenant.

permit (principal, action == Action::"delete", resource is Human)
when { resource has tenant && principal in resource.tenant.admin };

permit (principal, action == Action::"delete", resource is Device)
when { resource has tenant && principal in resource.tenant.admin };

permit (principal, action == Action::"delete", resource is ServiceAccount)
when { resource has tenant && principal in resource.tenant.admin };

permit (principal, action == Action::"delete", resource is Workload)
when { resource has tenant && principal in resource.tenant.admin };

permit (principal, action == Action::"delete", resource is Application)
when { resource has tenant && principal in resource.tenant.admin };

permit (principal, action == Action::"delete", resource is Agent)
when { resource has tenant && principal in resource.tenant.admin };

// What admins grant at runtime, on one device or on the whole tenant.

@grant("device_viewer")
permit (principal in ?principal, action == Action::"read", resource is Device in ?resource);

@grant("device_operator")
permit (principal in ?principal, action in [Action::"read", Action::"update"], resource is Device in ?resource);

// A tenant's admins manage its members and invitations; so do Atom's
// platform administrators.

permit (principal, action == Action::"manage_members", resource is Tenant)
when { principal in resource.admin };

permit (principal, action == Action::"manage_members", resource is Tenant)
when { context.platform_roles.contains("atom-admin") };

// A caller manages its own credentials; a tenant's admins manage those of
// the callers in their tenant, and Atom's platform administrators anyone's.

permit (principal, action == Action::"manage_credentials", resource is Human)
when { resource == principal || (resource has tenant && principal in resource.tenant.admin) || context.platform_roles.contains("atom-admin") };

permit (principal, action == Action::"manage_credentials", resource is Device)
when { resource == principal || (resource has tenant && principal in resource.tenant.admin) || context.platform_roles.contains("atom-admin") };

permit (principal, action == Action::"manage_credentials", resource is ServiceAccount)
when { resource == principal || (resource has tenant && principal in resource.tenant.admin) || context.platform_roles.contains("atom-admin") };

permit (principal, action == Action::"manage_credentials", resource is Workload)
when { resource == principal || (resource has tenant && principal in resource.tenant.admin) || context.platform_roles.contains("atom-admin") };

permit (principal, action == Action::"manage_credentials", resource is Application)
when { resource == principal || (resource has tenant && principal in resource.tenant.admin) || context.platform_roles.contains("atom-admin") };

permit (principal, action == Action::"manage_credentials", resource is Agent)
when { resource == principal || (resource has tenant && principal in resource.tenant.admin) || context.platform_roles.contains("atom-admin") };

// Services, workloads and applications are for the tenant's admins, as
// devices are.

permit (principal, action == Action::"read", resource is ServiceAccount)
when { resource has tenant && principal in resource.tenant.admin };

permit (principal, action == Action::"read", resource is Workload)
when { resource has tenant && principal in resource.tenant.admin };

permit (principal, action == Action::"read", resource is Application)
when { resource has tenant && principal in resource.tenant.admin };

// Every caller sees itself.

permit (principal, action == Action::"read", resource is ServiceAccount)
when { resource == principal };

permit (principal, action == Action::"read", resource is Workload)
when { resource == principal };

permit (principal, action == Action::"read", resource is Application)
when { resource == principal };

// Atom's platform administrators read, manage and remove every caller and
// tenant.

permit (principal, action in [Action::"read", Action::"update", Action::"delete"], resource is Tenant)
when { context.platform_roles.contains("atom-admin") };

permit (principal, action in [Action::"read", Action::"update", Action::"delete"], resource is Human)
when { context.platform_roles.contains("atom-admin") };

permit (principal, action in [Action::"read", Action::"update", Action::"delete"], resource is Device)
when { context.platform_roles.contains("atom-admin") };

permit (principal, action in [Action::"read", Action::"update", Action::"delete"], resource is ServiceAccount)
when { context.platform_roles.contains("atom-admin") };

permit (principal, action in [Action::"read", Action::"update", Action::"delete"], resource is Workload)
when { context.platform_roles.contains("atom-admin") };

permit (principal, action in [Action::"read", Action::"update", Action::"delete"], resource is Application)
when { context.platform_roles.contains("atom-admin") };

permit (principal, action in [Action::"read", Action::"update", Action::"delete"], resource is Agent)
when { context.platform_roles.contains("atom-admin") };

// Above any tenant. A person may start a tenant of their own; Atom's
// platform administrators run the platform.

permit (principal is Human, action == Action::"create_tenant", resource is Platform);

permit (principal, action in [Action::"create_tenant", Action::"manage_platform", Action::"read_platform", Action::"rotate_keys", Action::"check_access", Action::"provision_pki"], resource is Platform)
when { context.platform_roles.contains("atom-admin") };

// A tenant's admins ask on behalf of its callers, provision its certificate
// authority and execute its custom API endpoints; so do Atom's platform
// administrators.

permit (principal, action in [Action::"check_access", Action::"provision_pki", Action::"call_endpoints"], resource is Tenant)
when { principal in resource.admin || context.platform_roles.contains("atom-admin") };

// A tenant's members read its files; its admins replace and remove them.
// Atom's platform administrators reach every file. A public file is read by
// anyone, and a signed link by whoever holds it: Atom checks those itself.

permit (principal, action == Action::"read", resource is File)
when { resource has tenant };

permit (principal, action in [Action::"update", Action::"delete"], resource is File)
when { resource has tenant && principal in resource.tenant.admin };

permit (principal, action in [Action::"read", Action::"update", Action::"delete"], resource is File)
when { context.platform_roles.contains("atom-admin") };

// A tenant's admins manage who has access to its records, and so do Atom's
// platform administrators. Whoever is granted a device, to operate it even,
// does not pass it on.

permit (principal, action == Action::"manage_access", resource is Tenant)
when { principal in resource.admin || context.platform_roles.contains("atom-admin") };

permit (principal, action == Action::"manage_access", resource is Human)
when { (resource has tenant && principal in resource.tenant.admin) || context.platform_roles.contains("atom-admin") };

permit (principal, action == Action::"manage_access", resource is Device)
when { (resource has tenant && principal in resource.tenant.admin) || context.platform_roles.contains("atom-admin") };

permit (principal, action == Action::"manage_access", resource is ServiceAccount)
when { (resource has tenant && principal in resource.tenant.admin) || context.platform_roles.contains("atom-admin") };

permit (principal, action == Action::"manage_access", resource is Workload)
when { (resource has tenant && principal in resource.tenant.admin) || context.platform_roles.contains("atom-admin") };

permit (principal, action == Action::"manage_access", resource is Application)
when { (resource has tenant && principal in resource.tenant.admin) || context.platform_roles.contains("atom-admin") };

permit (principal, action == Action::"manage_access", resource is Agent)
when { (resource has tenant && principal in resource.tenant.admin) || context.platform_roles.contains("atom-admin") };

permit (principal, action == Action::"manage_access", resource is File)
when { (resource has tenant && principal in resource.tenant.admin) || context.platform_roles.contains("atom-admin") };
