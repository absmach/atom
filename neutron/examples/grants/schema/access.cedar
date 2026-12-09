// Racks are visible to every member.
permit (principal, action == Action::"read", resource is Rack)
when { principal in resource.shop.member };

// A viewer grant shows machines: on one machine, a rack, or the whole shop.
@grant("viewer")
permit (principal == ?principal, action == Action::"read", resource is Machine in ?resource);
