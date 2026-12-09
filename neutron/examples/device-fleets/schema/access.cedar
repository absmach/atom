permit (principal, action == Action::"read", resource is Device)
when { resource has tenant && principal in resource.tenant.admin };

permit (principal, action == Action::"update", resource is Device)
when { resource has tenant && principal in resource.tenant.admin };

permit (principal, action in [Action::"read", Action::"update"], resource is Fleet)
when { principal in resource.tenant.admin };

permit (principal, action == Action::"update", resource is Tenant)
when { principal in resource.admin };

@grant("device_viewer")
permit (principal in ?principal, action == Action::"read", resource is Device in ?resource);
