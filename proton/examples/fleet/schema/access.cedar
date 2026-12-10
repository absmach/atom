permit (principal, action == Action::"read", resource is Org)
when { principal in resource.viewer };

// Devices

permit (principal, action == Action::"read", resource is Device)
when { principal in resource.org.viewer || principal == resource };

permit (principal, action == Action::"update", resource is Device)
when { principal in resource.org.operator };

permit (principal, action == Action::"delete", resource is Device)
when { principal in resource.org.admin };

// Readings: only a device creates them, and only its own.

permit (principal, action == Action::"read", resource is Reading)
when { principal in resource.org.viewer };

permit (principal is Device, action == Action::"create", resource is Reading)
when { principal == resource.device };

permit (principal, action == Action::"delete", resource is Reading)
when { principal in resource.org.admin };

// Alerts

permit (principal, action == Action::"read", resource is Alert)
when { principal in resource.org.viewer || (resource has handler && resource.handler == principal) };

permit (principal is Device, action == Action::"create", resource is Alert)
when { principal == resource.device };

permit (principal, action == Action::"update", resource is Alert)
when { principal in resource.org.operator || (resource has handler && resource.handler == principal) };

permit (principal, action == Action::"delete", resource is Alert)
when { principal in resource.org.admin };

forbid (principal, action == Action::"update", resource is Alert)
when { resource.state == AlertState::"closed" }
unless { principal in resource.org.admin };

permit (principal, action == Action::"update.handler", resource is Alert)
when { principal in resource.org.operator };
