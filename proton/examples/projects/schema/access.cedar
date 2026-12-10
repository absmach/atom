// Workspaces

permit (principal, action == Action::"read", resource is Workspace)
when { principal in resource.viewer };

permit (principal, action == Action::"update", resource is Workspace)
when { principal in resource.admin };

// Projects

permit (principal, action == Action::"read", resource is Project)
when {
  principal in resource.workspace.viewer ||
  resource.members.contains(principal) ||
  resource.owner == principal
};

permit (principal, action == Action::"create", resource is Project)
when { principal in resource.workspace.editor };

permit (principal, action == Action::"update", resource is Project)
when { principal in resource.workspace.editor || resource.owner == principal };

permit (principal, action == Action::"delete", resource is Project)
when { principal in resource.workspace.admin || resource.owner == principal };

forbid (principal, action == Action::"update", resource is Project)
when { resource.status == Status::"archived" }
unless { principal in resource.workspace.admin };

permit (principal, action == Action::"read.budget", resource is Project)
when { principal in resource.workspace.admin || resource.owner == principal };

permit (principal, action == Action::"update.budget", resource is Project)
when { principal in resource.workspace.admin };

// Tasks

permit (principal, action == Action::"read", resource is Task)
when {
  principal in resource.workspace.viewer ||
  resource.project.members.contains(principal) ||
  resource.project.owner == principal
};

permit (principal, action == Action::"create", resource is Task)
when {
  principal in resource.workspace.editor ||
  resource.project.members.contains(principal)
};

permit (principal, action == Action::"update", resource is Task)
when {
  principal in resource.workspace.editor ||
  (resource has assignee && resource.assignee == principal) ||
  resource.project.owner == principal
};

permit (principal, action == Action::"delete", resource is Task)
when { principal in resource.workspace.editor || resource.project.owner == principal };
