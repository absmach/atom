permit (principal, action == Action::"read", resource is Device)
when { resource has tenant && principal in resource.tenant.admin };

permit (principal, action == Action::"update", resource is Device)
when { resource has tenant && principal in resource.tenant.admin };

// A fleet's grants reach its devices: only admins say which fleet one is in,
// and a device that is an admin not its own.
permit (principal, action == Action::"update.fleet", resource is Device)
when { resource has tenant && principal in resource.tenant.admin && resource != principal };

// Admins delete the tenant's callers: devices, people and services.
permit (principal, action == Action::"delete", resource is Device)
when { resource has tenant && principal in resource.tenant.admin };

permit (principal, action == Action::"delete", resource is Human)
when { resource has tenant && principal in resource.tenant.admin };

permit (principal, action == Action::"delete", resource is ServiceAccount)
when { resource has tenant && principal in resource.tenant.admin };

permit (principal, action == Action::"delete", resource is Workload)
when { resource has tenant && principal in resource.tenant.admin };

permit (principal, action == Action::"delete", resource is Application)
when { resource has tenant && principal in resource.tenant.admin };

permit (principal, action == Action::"delete", resource is Agent)
when { resource has tenant && principal in resource.tenant.admin };

permit (principal, action in [Action::"read", Action::"update"], resource is Fleet)
when { principal in resource.tenant.admin };

permit (principal, action == Action::"update", resource is Tenant)
when { principal in resource.admin };

@grant("device_viewer")
permit (principal in ?principal, action == Action::"read", resource is Device in ?resource);

// A device publishes on a channel it is connected to as a publisher, and
// subscribes where it is a subscriber; admins see and manage channels.
permit (principal, action == Action::"publish", resource is Channel)
when { principal is Device && resource.publishers.contains(principal) };

permit (principal, action == Action::"subscribe", resource is Channel)
when { principal is Device && resource.subscribers.contains(principal) };

permit (principal, action in [Action::"read", Action::"update"], resource is Channel)
when { principal in resource.tenant.admin };

// Or through a grant: a fleet of devices publishing on a channel.
@grant("publisher")
permit (principal in ?principal, action == Action::"publish", resource is Channel in ?resource);
