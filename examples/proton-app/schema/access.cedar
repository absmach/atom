// Marketplace: every member sees it; nobody edits it through the app.

permit (principal, action == Action::"read", resource is Marketplace)
when { principal in resource.member };

// Businesses: visitors see active ones; the owner sees and edits their own.
// Providers open businesses for themselves. Admins take a business down.

permit (principal, action == Action::"read", resource is Business)
when {
  principal in resource.marketplace.member &&
  (resource.active || resource.owner == principal)
};

permit (principal, action == Action::"read", resource is Business)
when { principal in resource.marketplace.admin };

permit (principal, action == Action::"create", resource is Business)
when { principal in resource.marketplace.provider && resource.owner == principal };

permit (principal, action == Action::"update", resource is Business)
when { principal in resource.marketplace.member && resource.owner == principal };

permit (principal, action == Action::"delete", resource is Business)
when {
  principal in resource.marketplace.admin ||
  (principal in resource.marketplace.member && resource.owner == principal)
};

forbid (principal, action == Action::"update.owner", resource is Business);

// Services: visitors see active services of active businesses; the owner
// sees and manages all of theirs.

permit (principal, action == Action::"read", resource is Service)
when {
  principal in resource.marketplace.member &&
  (
    (resource.active && resource.business.active) ||
    resource.business.owner == principal
  )
};

permit (principal, action in [Action::"create", Action::"update", Action::"delete"], resource is Service)
when { principal in resource.marketplace.member && resource.business.owner == principal };

forbid (principal, action == Action::"update.business", resource is Service);

// The calendar: everyone sees when the owner works and which time is
// blocked, not why. The owner sets both.

permit (principal, action == Action::"read", resource is WorkingHours)
when { principal in resource.marketplace.member };

permit (principal, action in [Action::"create", Action::"update", Action::"delete"], resource is WorkingHours)
when {
  principal in resource.marketplace.member &&
  resource.business.owner == principal &&
  resource.weekday >= 0 && resource.weekday <= 6 &&
  resource.opensAt >= 0 && resource.opensAt < resource.closesAt && resource.closesAt <= 1440
};

forbid (principal, action == Action::"update.business", resource is WorkingHours);

permit (principal, action == Action::"read", resource is TimeOff)
when { principal in resource.marketplace.member };

permit (principal, action == Action::"read.reason", resource is TimeOff)
when { resource.business.owner == principal };

permit (principal, action in [Action::"create", Action::"update", Action::"delete"], resource is TimeOff)
when {
  principal in resource.marketplace.member &&
  resource.business.owner == principal &&
  resource.startsAt < resource.endsAt
};

forbid (principal, action == Action::"update.business", resource is TimeOff);

// Bookings: everyone sees which slots are taken, so the calendar shows free
// time. Who booked, their contact and note are for the guest and the owner.

permit (principal, action == Action::"read", resource is Booking)
when { principal in resource.marketplace.member };

permit (
  principal,
  action in [
    Action::"read.customer",
    Action::"read.contactName",
    Action::"read.contactEmail",
    Action::"read.contactPhone",
    Action::"read.note"
  ],
  resource is Booking
)
when { resource.customer == principal || resource.business.owner == principal };

// A guest books for themselves: an active service of an active business, in
// the future, for exactly the service's duration.
permit (principal, action == Action::"create", resource is Booking)
when {
  principal in resource.marketplace.member &&
  resource.customer == principal &&
  resource.service.business == resource.business &&
  resource.service.active &&
  resource.business.active &&
  resource.status == BookingStatus::"confirmed" &&
  !(resource has cancelledAt) &&
  !(resource has cancelledBy) &&
  !(resource has cancelReason) &&
  resource.startsAt > context.now &&
  resource.endsAt == resource.startsAt + resource.service.duration
};

// The owner moves bookings, adds notes, and marks them completed or no-show.
permit (principal, action == Action::"update", resource is Booking)
when { principal in resource.marketplace.member && resource.business.owner == principal };

// Staff: at runtime, the owner gives people (or a team) what they need to
// work the business's bookings: who booked, how to reach them, and changing
// them. A grant on the business covers all its bookings. Only the owner makes
// them: staff do not bring in more staff.
permit (principal, action == Action::"manage_access", resource is Business)
when { principal in resource.marketplace.member && resource.owner == principal };

permit (principal, action == Action::"manage_access", resource is Booking)
when { principal in resource.marketplace.member && resource.business.owner == principal };

@grant("staff")
permit (
  principal in ?principal,
  action in [
    Action::"read",
    Action::"update",
    Action::"read.customer",
    Action::"read.contactName",
    Action::"read.contactEmail",
    Action::"read.contactPhone",
    Action::"read.note",
    Action::"update.startsAt",
    Action::"update.endsAt",
    Action::"update.status",
    Action::"update.note"
  ],
  resource is Booking in ?resource
);

// Whose booking it is, for what, and when it was made never change.
forbid (
  principal,
  action in [
    Action::"update.business",
    Action::"update.service",
    Action::"update.customer",
    Action::"update.contactName",
    Action::"update.contactEmail",
    Action::"update.contactPhone",
    Action::"update.createdAt"
  ],
  resource is Booking
);

// Cancelling: everyone sees that a slot was freed; who cancelled and why is
// for the guest and the owner. The guest cancels their own booking up to 30
// minutes before it starts; the owner cancels any of theirs, any time.

permit (principal, action == Action::"update", resource is Booking)
when {
  principal in resource.marketplace.member &&
  resource.customer == principal &&
  resource.startsAt > context.now + 1800
};

// A cancelled booking names who cancelled it, and is closed to everyone else.
forbid (principal, action == Action::"update", resource is Booking)
when { resource has cancelledAt || resource has cancelledBy }
unless {
  resource has cancelledAt &&
  resource has cancelledBy && resource.cancelledBy == principal
};

// Moving a booking, its status and the note stay with the owner and staff.
permit (
  principal,
  action in [
    Action::"update.startsAt",
    Action::"update.endsAt",
    Action::"update.status",
    Action::"update.note"
  ],
  resource is Booking
)
when { resource.business.owner == principal };

permit (
  principal,
  action in [
    Action::"update.cancelledAt",
    Action::"update.cancelledBy",
    Action::"update.cancelReason"
  ],
  resource is Booking
)
when {
  resource.status == BookingStatus::"confirmed" &&
  (
    (resource.customer == principal && resource.startsAt > context.now + 1800) ||
    resource.business.owner == principal
  )
};

permit (principal, action in [Action::"read.cancelledBy", Action::"read.cancelReason"], resource is Booking)
when { resource.customer == principal || resource.business.owner == principal };

// Reviews: everyone reads them. A guest rates a service from 1 to 5, but not
// one of their own business's. The author edits or deletes their review;
// admins remove abusive ones.

permit (principal, action == Action::"read", resource is Review)
when { principal in resource.marketplace.member };

permit (principal, action == Action::"create", resource is Review)
when {
  principal in resource.marketplace.member &&
  resource.author == principal &&
  resource.service.active &&
  resource.service.business.owner != principal &&
  resource.rating >= 1 && resource.rating <= 5
};

permit (principal, action == Action::"update", resource is Review)
when { principal in resource.marketplace.member && resource.author == principal };

forbid (
  principal,
  action in [Action::"update.service", Action::"update.author", Action::"update.createdAt"],
  resource is Review
);

permit (principal, action == Action::"delete", resource is Review)
when {
  principal in resource.marketplace.admin ||
  (principal in resource.marketplace.member && resource.author == principal)
};
