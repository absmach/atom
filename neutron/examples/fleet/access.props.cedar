@never("devices never delete readings")
@as("member")
permit (principal, action == Action::"delete", resource is Reading);

@always("only a device writes its own readings")
permit (principal, action == Action::"create", resource is Reading)
when { principal is Device && principal == resource.device };

@never("viewers never reopen closed alerts")
@as("viewer")
permit (principal, action == Action::"update", resource is Alert)
when { resource.state == AlertState::"closed" };
