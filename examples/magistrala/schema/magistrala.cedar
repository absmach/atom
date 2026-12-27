// Groups: operators see and shape them; others see what they are granted.

permit (principal, action == Action::"read", resource is Group)
when { principal in resource.workspace.group_operator };

permit (principal, action in [Action::"create", Action::"update", Action::"delete"], resource is Group)
when { principal in resource.workspace.group_operator };

// Who has access to what follows from the groups. So only group operators say
// what is in which: whoever may edit a device or a channel, and nothing more,
// cannot move it to a group where they have other rights. Nor does a device move
// itself: what is granted to a group reaches the devices in it.

permit (principal, action == Action::"update.parent", resource is Group)
when { principal in resource.workspace.group_operator };

permit (principal, action == Action::"update.group", resource is Device)
when { resource has tenant && principal in resource.tenant.group_operator && resource != principal };

permit (principal, action == Action::"update.group", resource is Channel)
when { principal in resource.workspace.group_operator };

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

// Every member sees the workspace, whatever roles they hold: the tenant's
// guard admits only its members.

permit (principal, action == Action::"read", resource is Workspace);

// Admins manage the workspace.

permit (principal, action == Action::"update", resource is Workspace)
when { principal in resource.admin };

// Operators manage who has access to groups, devices and channels; admins to
// the whole workspace, and its custom roles. Whoever is granted a record, to
// manage it even, does not pass it on.

permit (principal, action == Action::"manage_access", resource is Group)
when { principal in resource.workspace.operator };

permit (principal, action == Action::"manage_access", resource is Device)
when { resource has tenant && principal in resource.tenant.operator };

permit (principal, action == Action::"manage_access", resource is Channel)
when { principal in resource.workspace.operator };

permit (principal, action == Action::"manage_access", resource is Workspace)
when { principal in resource.admin || context.platform_roles.contains("atom-admin") };

// What admins and operators grant at runtime, on one record, a group (and
// everything in it), or the whole workspace. A viewer or manager of a group's
// devices or channels sees that group and the groups in it; one of a single
// device or channel sees no group.

@grant("device_viewer")
permit (principal in ?principal, action == Action::"read", resource is Device in ?resource);

@grant("device_viewer")
permit (principal in ?principal, action == Action::"read", resource is Group in ?resource);

@grant("device_manager")
permit (principal in ?principal, action in [Action::"read", Action::"update"], resource is Device in ?resource);

@grant("device_manager")
permit (principal in ?principal, action == Action::"read", resource is Group in ?resource);

@grant("channel_viewer")
permit (principal in ?principal, action == Action::"read", resource is Channel in ?resource);

@grant("channel_viewer")
permit (principal in ?principal, action == Action::"read", resource is Group in ?resource);

@grant("channel_manager")
permit (principal in ?principal, action in [Action::"read", Action::"update"], resource is Channel in ?resource);

@grant("channel_manager")
permit (principal in ?principal, action == Action::"read", resource is Group in ?resource);

// A person (a dashboard, a test client) may be granted messaging too.
@grant("channel_publisher")
permit (principal in ?principal, action in [Action::"read", Action::"publish"], resource is Channel in ?resource);

@grant("channel_subscriber")
permit (principal in ?principal, action in [Action::"read", Action::"subscribe"], resource is Channel in ?resource);

// Above any workspace. A person may start a workspace of their own; Atom's
// platform administrators run the platform and reach every workspace.

permit (principal is Human, action == Action::"create_tenant", resource is Platform);

permit (principal, action in [Action::"create_tenant", Action::"manage_platform", Action::"read_platform", Action::"rotate_keys", Action::"check_access", Action::"provision_pki"], resource is Platform)
when { context.platform_roles.contains("atom-admin") };

permit (principal, action in [Action::"read", Action::"update", Action::"delete"], resource is Workspace)
when { context.platform_roles.contains("atom-admin") };

// A workspace's admins manage its members and invitations, ask on behalf of
// its callers, provision its certificate authority and execute its custom
// API endpoints; so do Atom's platform administrators.

permit (principal, action in [Action::"manage_members", Action::"check_access", Action::"provision_pki", Action::"call_endpoints"], resource is Workspace)
when { principal in resource.admin || context.platform_roles.contains("atom-admin") };

// A workspace's admins delete its callers, and Atom's platform administrators
// anyone. For devices, that adds to what operators do above.

permit (principal, action == Action::"delete", resource is Human)
when { (resource has tenant && principal in resource.tenant.admin) || context.platform_roles.contains("atom-admin") };

permit (principal, action in [Action::"read", Action::"delete"], resource is Device)
when { context.platform_roles.contains("atom-admin") };

permit (principal, action == Action::"delete", resource is ServiceAccount)
when { (resource has tenant && principal in resource.tenant.admin) || context.platform_roles.contains("atom-admin") };

permit (principal, action == Action::"delete", resource is Workload)
when { (resource has tenant && principal in resource.tenant.admin) || context.platform_roles.contains("atom-admin") };

permit (principal, action == Action::"delete", resource is Application)
when { (resource has tenant && principal in resource.tenant.admin) || context.platform_roles.contains("atom-admin") };

permit (principal, action == Action::"delete", resource is Agent)
when { (resource has tenant && principal in resource.tenant.admin) || context.platform_roles.contains("atom-admin") };

// A caller manages its own credentials; a workspace's admins manage those of
// its callers, and Atom's platform administrators anyone's.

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
