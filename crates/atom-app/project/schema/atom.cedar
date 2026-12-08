// Members of a tenant see the callers that belong to it, and every caller
// sees itself.

permit (principal, action == Action::"read", resource is Human)
when { resource has tenant && principal in resource.tenant.member };

permit (principal, action == Action::"read", resource is Human)
when { resource == principal };

permit (principal, action == Action::"read", resource is Device)
when { resource has tenant && principal in resource.tenant.member };

permit (principal, action == Action::"read", resource is Device)
when { resource == principal };
