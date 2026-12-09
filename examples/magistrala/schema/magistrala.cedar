// Groups: members see them; operators shape them.

permit (principal, action == Action::"read", resource is Group)
when { principal in resource.workspace.member };

permit (principal, action in [Action::"create", Action::"update", Action::"delete"], resource is Group)
when { principal in resource.workspace.operator };

// Devices: operators see and manage every device of the workspace; others
// what they are granted. A device sees itself.

permit (principal, action in [Action::"read", Action::"update", Action::"delete"], resource is Device)
when { resource has tenant && principal in resource.tenant.operator };

permit (principal, action == Action::"read", resource is Device)
when { resource == principal };

// Channels: operators see and manage them; others what they are granted.

permit (principal, action in [Action::"read", Action::"create", Action::"update", Action::"delete"], resource is Channel)
when { principal in resource.workspace.operator };

// Messaging, as the broker asks: a device publishes on a channel it is
// connected to as a publisher, and subscribes where it is a subscriber.

permit (principal, action == Action::"publish", resource is Channel)
when { principal is Device && resource.publishers.contains(principal) };

permit (principal, action == Action::"subscribe", resource is Channel)
when { principal is Device && resource.subscribers.contains(principal) };

// Admins manage the workspace, and so its custom roles.

permit (principal, action == Action::"update", resource is Workspace)
when { principal in resource.admin };

// What admins and operators grant at runtime, on one record, a group (and
// everything in it), or the whole workspace.

@grant("device_viewer")
permit (principal in ?principal, action == Action::"read", resource is Device in ?resource);

@grant("device_manager")
permit (principal in ?principal, action in [Action::"read", Action::"update"], resource is Device in ?resource);

@grant("channel_viewer")
permit (principal in ?principal, action == Action::"read", resource is Channel in ?resource);

@grant("channel_manager")
permit (principal in ?principal, action in [Action::"read", Action::"update"], resource is Channel in ?resource);

// A person (a dashboard, a test client) may be granted messaging too.
@grant("channel_publisher")
permit (principal in ?principal, action in [Action::"read", Action::"publish"], resource is Channel in ?resource);

@grant("channel_subscriber")
permit (principal in ?principal, action in [Action::"read", Action::"subscribe"], resource is Channel in ?resource);
