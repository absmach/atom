// What must hold whatever the rules become: `atom prove` tries every case.

@never("a customer changes an item outside of reserving")
permit (principal, action == Action::"update", resource is Item)
when {
  !(principal in resource.shop.admin) &&
  context.operation != "Item.reserve" &&
  context.operation != "Reservation.release"
};

@never("what was paid for goes back to the stock")
permit (principal, action == Action::"delete", resource is Reservation)
when { resource.paid };

@never("a reservation is made for somebody else")
permit (principal, action == Action::"create", resource is Reservation)
when { resource.owner != principal };
