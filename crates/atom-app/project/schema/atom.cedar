// Members of a tenant see the people who belong to it, and every caller sees
// itself. Devices are for the tenant's admins, and for whoever an admin
// grants them to.

permit (principal, action == Action::"read", resource is Human)
when { resource has tenant && principal in resource.tenant.member };

permit (principal, action == Action::"read", resource is Human)
when { resource == principal };

permit (principal, action == Action::"read", resource is Device)
when { resource has tenant && principal in resource.tenant.admin };

permit (principal, action == Action::"read", resource is Device)
when { resource == principal };

// Members see their tenant, as Atom's membership has always let them.

permit (principal, action == Action::"read", resource is Tenant)
when { principal in resource.member };

// Admins manage the tenant (its custom roles) and its devices, and so who may
// see or operate them.

permit (principal, action == Action::"update", resource is Tenant)
when { principal in resource.admin };

permit (principal, action == Action::"update", resource is Device)
when { resource has tenant && principal in resource.tenant.admin };

// What admins grant at runtime, on one device or on the whole tenant.

@grant("device_viewer")
permit (principal in ?principal, action == Action::"read", resource is Device in ?resource);

@grant("device_operator")
permit (principal in ?principal, action in [Action::"read", Action::"update"], resource is Device in ?resource);

// Atom's platform administrators (`atom-admin`, a role held outside any
// tenant) see and manage every tenant, its people and its devices.

permit (principal, action in [Action::"read", Action::"update"], resource is Tenant)
when { context.platform_roles.contains("atom-admin") };

permit (principal, action == Action::"read", resource is Human)
when { context.platform_roles.contains("atom-admin") };

permit (principal, action in [Action::"read", Action::"update"], resource is Device)
when { context.platform_roles.contains("atom-admin") };
