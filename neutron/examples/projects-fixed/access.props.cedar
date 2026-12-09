// Properties the access policies must satisfy. `neutron prove` checks each
// one for every possible record and caller, not just for test fixtures.
//
// @never("..."):  no allowed request matches the policy.
// @always("..."): every allowed request on the action meets the condition.
// @as("role"):    the caller has that role ("member": no role at all).

@never("viewers never delete projects they do not own")
@as("viewer")
permit (principal, action == Action::"delete", resource is Project)
when { resource.owner != principal };

@never("members without a role never see budgets")
@as("member")
permit (principal, action == Action::"read.budget", resource is Project)
when { resource.owner != principal };

@always("archived projects change only through admins")
permit (principal, action == Action::"update", resource is Project)
when { resource.status != Status::"archived" || principal in resource.workspace.admin };

@never("viewers only change tasks they own or are assigned")
@as("viewer")
permit (principal, action == Action::"update", resource is Task)
when {
  resource.project.owner != principal &&
  !(resource has assignee && resource.assignee == principal)
};
