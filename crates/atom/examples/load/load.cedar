permit (principal, action in [Action::"read", Action::"create", Action::"update"], resource is Note)
when { resource.owner == principal };

permit (principal, action == Action::"read", resource is Team)
when { principal in resource.tenant.admin };

@grant("document_viewer")
permit (principal in ?principal, action == Action::"read", resource is Document in ?resource);

@grant("folder_viewer")
permit (principal in ?principal, action == Action::"read", resource is Page in ?resource);

permit (principal, action in [Action::"read", Action::"update"], resource is Ticket)
when { principal in resource.tenant.admin };

permit (principal, action in [Action::"read", Action::"update"], resource is Stock)
when { principal in resource.tenant.member };

permit (principal, action in [Action::"renew", Action::"renew_script", Action::"keep"], resource is Note)
when { resource.owner == principal };

permit (principal, action in [Action::"put", Action::"put_script", Action::"look", Action::"keep"], resource is Stock)
when { principal in resource.tenant.member };
