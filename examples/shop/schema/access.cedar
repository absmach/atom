// Whoever is in the shop sees its items, and may reserve them.
permit (principal, action in [Action::"read", Action::"reserve"], resource is Item)
when { principal in resource.shop.member };

// An admin keeps the items: name, price and stock.
permit (principal, action in [Action::"create", Action::"update", Action::"delete"], resource is Item)
when { principal in resource.shop.admin };

// While they reserve, a customer changes the stock. `context.operation` is set
// by Atom alone: a request of their own to change it is refused.
permit (principal, action == Action::"update", resource is Item)
when { context.operation == "Item.reserve" && principal in resource.shop.member };

// Only the stock. A field with a rule of its own is changed by that rule alone:
// name and price stay an admin's, whatever the code of the operation does.
permit (principal, action in [Action::"update.name", Action::"update.price"], resource is Item)
when { principal in resource.shop.admin };

// A reservation is its owner's, and is made only by reserving.
permit (principal, action == Action::"read", resource is Reservation)
when { resource.owner == principal || principal in resource.shop.admin };
permit (principal, action == Action::"create", resource is Reservation)
when {
  context.operation == "Item.reserve" &&
  principal in resource.shop.member &&
  resource.owner == principal &&
  !resource.paid
};

// An admin marks it as paid, and changes nothing else about it.
permit (principal, action == Action::"update", resource is Reservation)
when { principal in resource.shop.admin };
forbid (principal, action in [Action::"update.item", Action::"update.owner", Action::"update.quantity", Action::"update.total", Action::"update.note"], resource is Reservation);

// A job puts back what nobody paid for. It runs as a service that Atom keeps
// for it, which holds the platform role `shop-jobs` and is in no shop.
permit (principal is ServiceAccount, action in [Action::"read", Action::"release"], resource is Reservation)
when { context.platform_roles.contains("shop-jobs") };
permit (principal is ServiceAccount, action == Action::"delete", resource is Reservation)
when { context.operation == "Reservation.release" && context.platform_roles.contains("shop-jobs") && !resource.paid };
permit (principal is ServiceAccount, action == Action::"read", resource is Item)
when { context.platform_roles.contains("shop-jobs") };
permit (principal is ServiceAccount, action == Action::"update", resource is Item)
when { context.operation == "Reservation.release" && context.platform_roles.contains("shop-jobs") };
