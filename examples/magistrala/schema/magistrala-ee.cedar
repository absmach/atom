// Rules: operators see and manage them; their owner too; others by a grant.

permit (principal, action in [Action::"read", Action::"create", Action::"update", Action::"delete"], resource is Rule)
when { principal in resource.workspace.operator };

permit (principal, action in [Action::"read", Action::"update", Action::"delete"], resource is Rule)
when { principal in resource.workspace.member && resource.owner == principal };

// A rule's owner and workspace never change.
forbid (principal, action in [Action::"update.owner", Action::"update.workspace"], resource is Rule);

// Only operators choose what a rule reads and where its results go. The rules
// engine reads every channel: otherwise an owner or an editor could point a
// rule at a channel they may not read, and have its messages sent on.
permit (principal, action in [Action::"update.inputChannel", Action::"update.outputs"], resource is Rule)
when { principal in resource.workspace.operator };

// Its alarms go with a rule: only group operators move one to another group.
permit (principal, action == Action::"update.group", resource is Rule)
when { principal in resource.workspace.group_operator };

// Alarms: the rules engine raises them (a service account with the `engine`
// role); operators see and handle all of them, an assignee hers.

permit (principal, action == Action::"create", resource is Alarm)
when { principal is ServiceAccount && principal in resource.workspace.engine };

permit (principal, action in [Action::"read", Action::"update", Action::"delete"], resource is Alarm)
when { principal in resource.workspace.operator };

permit (principal, action in [Action::"read", Action::"update"], resource is Alarm)
when { principal in resource.workspace.member && resource has assignee && resource.assignee == principal };

// Only operators assign alarms; what an alarm is about never changes.
permit (principal, action == Action::"update.assignee", resource is Alarm)
when { principal in resource.workspace.operator };

forbid (
  principal,
  action in [
    Action::"update.rule",
    Action::"update.workspace",
    Action::"update.channel",
    Action::"update.device",
    Action::"update.measurement",
    Action::"update.value",
    Action::"update.cause",
    Action::"update.createdAt"
  ],
  resource is Alarm
);

// Grants: on a rule (and so its alarms), a group, or the whole workspace.
// Operators make them; a rule's owner too, on that rule.

permit (principal, action == Action::"manage_access", resource is Rule)
when {
  principal in resource.workspace.operator ||
  (principal in resource.workspace.member && resource.owner == principal)
};

permit (principal, action == Action::"manage_access", resource is Alarm)
when { principal in resource.workspace.operator };

@grant("rule_viewer")
permit (principal in ?principal, action == Action::"read", resource is Rule in ?resource);

@grant("rule_editor")
permit (principal in ?principal, action in [Action::"read", Action::"update"], resource is Rule in ?resource);

@grant("alarm_reader")
permit (principal in ?principal, action == Action::"read", resource is Alarm in ?resource);

// Handlers acknowledge and resolve: they update an alarm, but assign none.
@grant("alarm_handler")
permit (principal in ?principal, action in [Action::"read", Action::"update"], resource is Alarm in ?resource);
