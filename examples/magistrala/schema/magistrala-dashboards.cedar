// Dashboards: a member makes her own; its author sees, changes and deletes
// it; admins see and delete every one; shared with the workspace, every
// member sees it. Sharing with chosen people is a grant.

permit (principal, action == Action::"create", resource is Dashboard)
when { principal in resource.workspace.member && resource.author == principal };

permit (principal, action in [Action::"read", Action::"update", Action::"delete"], resource is Dashboard)
when { principal in resource.workspace.member && resource.author == principal };

permit (principal, action in [Action::"read", Action::"delete"], resource is Dashboard)
when { principal in resource.workspace.admin };

permit (principal, action == Action::"read", resource is Dashboard)
when { principal in resource.workspace.member && resource.share == DashboardShare::"workspace" };

// Whose dashboard it is and where it lives never change; only its author
// decides who it is shared with (a field with rules of its own takes only
// what they allow).
forbid (principal, action in [Action::"update.author", Action::"update.workspace"], resource is Dashboard);

permit (principal, action == Action::"update.share", resource is Dashboard)
when { principal in resource.workspace.member && resource.author == principal };

permit (principal, action == Action::"manage_access", resource is Dashboard)
when { principal in resource.workspace.member && resource.author == principal };

@grant("dashboard_viewer")
permit (principal in ?principal, action == Action::"read", resource is Dashboard in ?resource);

@grant("dashboard_editor")
permit (principal in ?principal, action in [Action::"read", Action::"update"], resource is Dashboard in ?resource);
