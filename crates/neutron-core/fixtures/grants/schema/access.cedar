// Racks are visible to every member.
permit (principal, action == Action::"read", resource is Rack)
when { principal in resource.shop.member };

// A viewer grant shows machines: on one machine, a rack, or the whole shop.
@grant("viewer")
permit (principal in ?principal, action == Action::"read", resource is Machine in ?resource);

// An operator grant lets a caller see and change machines. (Update alone
// would let them change what they cannot read: the prover refutes that.)
@grant("operator")
permit (principal in ?principal, action in [Action::"read", Action::"update"], resource is Machine in ?resource);
