// Rules of the marketplace, proved for every caller and record. "member" is
// a guest: a visitor who left their contact info. A property marked
// @without_grants is about the rules alone: an owner's staff grant widens it,
// on purpose.

// Businesses and services

@never("guests never open a business")
@as("member")
permit (principal, action == Action::"create", resource is Business);

@never("nobody edits a business they do not own")
permit (principal, action == Action::"update", resource is Business)
when { resource.owner != principal };

@never("nobody manages services of a business they do not own (create)")
permit (principal, action == Action::"create", resource is Service)
when { resource.business.owner != principal };

@never("nobody manages services of a business they do not own (update)")
permit (principal, action == Action::"update", resource is Service)
when { resource.business.owner != principal };

@never("nobody manages services of a business they do not own (delete)")
permit (principal, action == Action::"delete", resource is Service)
when { resource.business.owner != principal };

@never("guests never see inactive services")
@as("member")
permit (principal, action == Action::"read", resource is Service)
when { !resource.active || !resource.business.active };

// Calendar

@never("nobody sets working hours of a business they do not own")
permit (principal, action == Action::"update", resource is WorkingHours)
when { resource.business.owner != principal };

@never("nobody blocks time on a calendar they do not own")
permit (principal, action == Action::"create", resource is TimeOff)
when { resource.business.owner != principal };

// Bookings

@never("guests never book in someone else's name")
@as("member")
permit (principal, action == Action::"create", resource is Booking)
when { resource.customer != principal };

@always("bookings are in the future, for the service's duration, at an active business")
permit (principal, action == Action::"create", resource is Booking)
when {
  resource.startsAt > context.now &&
  resource.endsAt == resource.startsAt + resource.service.duration &&
  resource.service.business == resource.business &&
  resource.business.active && resource.service.active
};

@never("only the owner moves a booking, without a grant")
@without_grants
permit (principal, action == Action::"update.startsAt", resource is Booking)
when { resource.business.owner != principal };

@never("only the owner says how a booking went, without a grant")
@without_grants
permit (principal, action == Action::"update.status", resource is Booking)
when { resource.business.owner != principal };

@never("nobody but the guest and the owner sees a guest's email, without a grant")
@without_grants
permit (principal, action == Action::"read.contactEmail", resource is Booking)
when { resource.customer != principal && resource.business.owner != principal };

@never("nobody but the guest and the owner sees a guest's phone, without a grant")
@without_grants
permit (principal, action == Action::"read.contactPhone", resource is Booking)
when { resource.customer != principal && resource.business.owner != principal };

@never("nobody but the guest and the owner sees who booked, without a grant")
@without_grants
permit (principal, action == Action::"read.customer", resource is Booking)
when { resource.customer != principal && resource.business.owner != principal };

// Cancelling

@always("only the guest, 30 minutes or more ahead, or the owner, cancels a booking")
permit (principal, action == Action::"update.cancelledAt", resource is Booking)
when {
  (resource.customer == principal && resource.startsAt > context.now + 1800) ||
  resource.business.owner == principal
};

@always("a cancelled booking changes only for who cancelled it")
permit (principal, action == Action::"update", resource is Booking)
when {
  !(resource has cancelledAt) ||
  (resource has cancelledBy && resource.cancelledBy == principal)
};

@never("nobody books a slot that is already cancelled")
permit (principal, action == Action::"create", resource is Booking)
when { resource has cancelledAt };

// Reviews

@always("ratings are from 1 to 5, by the author, on someone else's service")
permit (principal, action == Action::"create", resource is Review)
when {
  resource.author == principal &&
  resource.rating >= 1 && resource.rating <= 5 &&
  resource.service.business.owner != principal
};

@never("nobody edits another's review")
permit (principal, action == Action::"update", resource is Review)
when { resource.author != principal };

@never("owners never delete a guest's review")
@as("provider")
permit (principal, action == Action::"delete", resource is Review)
when { resource.author != principal };
