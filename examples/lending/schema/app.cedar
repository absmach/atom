// ---- Items: every member sees them, admins manage them ----

permit (principal is Human, action == Action::"read", resource is Item);

permit (principal is Human, action == Action::"read.notes", resource is Item)
when { principal in resource.company.admin };

// An item starts at zero times lent, whoever adds it.
permit (principal is Human, action == Action::"create", resource is Item)
when { principal in resource.company.admin && resource.timesLent == 0 };

permit (principal is Human, action in [Action::"update", Action::"delete"], resource is Item)
when { principal in resource.company.admin };

// Counted by an approval, never set by hand.
permit (principal is Human, action == Action::"update.timesLent", resource is Item)
when { context.operation == "LoanRequest.approve" && principal in resource.company.admin };

// ---- Requests: members see their own, admins see all ----

permit (principal is Human, action == Action::"read", resource is LoanRequest)
when { resource.borrower == principal || principal in resource.company.admin };

// A member asks for themselves, for a period that is not over, and decides
// nothing about the request.
permit (principal is Human, action == Action::"create", resource is LoanRequest)
when {
  resource.borrower == principal &&
  resource.until > context.now &&
  resource.status == RequestStatus::"waiting" &&
  !(resource has decidedBy) &&
  !(resource has decidedAt) &&
  !(resource has note)
};

// Withdrawing is deleting one's own request while it waits.
permit (principal is Human, action == Action::"delete", resource is LoanRequest)
when { resource.borrower == principal && resource.status == RequestStatus::"waiting" };

// What was asked for never changes: withdraw it and ask again.
forbid (principal, action in [Action::"update.item", Action::"update.borrower", Action::"update.from", Action::"update.until", Action::"update.reason"], resource is LoanRequest);

// ---- Decisions: an admin's, once, and never on their own request ----

permit (principal is Human, action in [Action::"approve", Action::"refuse"], resource is LoanRequest)
when {
  principal in resource.company.admin &&
  resource.borrower != principal &&
  resource.status == RequestStatus::"waiting"
};

// The status, who decided, when, and the note are written by a decision only.
permit (principal is Human, action == Action::"update", resource is LoanRequest)
when {
  (context.operation == "LoanRequest.approve" || context.operation == "LoanRequest.refuse") &&
  principal in resource.company.admin &&
  resource.borrower != principal
};

// ---- Loans: made by an approval, ended by a return ----

permit (principal is Human, action == Action::"read", resource is Loan)
when { resource.request.borrower == principal || principal in resource.company.admin };

// A loan is of the item that was asked for, within the period asked for.
permit (principal is Human, action == Action::"create", resource is Loan)
when {
  context.operation == "LoanRequest.approve" &&
  principal in resource.company.admin &&
  resource.request.borrower != principal &&
  resource.item == resource.request.item &&
  resource.from >= resource.request.from &&
  resource.until == resource.request.until &&
  !(resource has returnedAt) &&
  !resource.overdue
};

// An admin marks a loan as returned, at a time that has passed.
permit (principal is Human, action == Action::"update", resource is Loan)
when {
  principal in resource.company.admin &&
  (!(resource has returnedAt) || (resource has returnedAt && resource.returnedAt <= context.now))
};

// A job marks the loans that are late. It runs as a service that Atom keeps
// for it, which holds the platform role `lending-jobs` and is in no company.
permit (principal is ServiceAccount, action == Action::"mark_overdue", resource is Company)
when { context.platform_roles.contains("lending-jobs") };
permit (principal is ServiceAccount, action == Action::"read", resource is Loan)
when { context.platform_roles.contains("lending-jobs") };
permit (principal is ServiceAccount, action in [Action::"update", Action::"update.overdue"], resource is Loan)
when { context.operation == "Company.mark_overdue" && context.platform_roles.contains("lending-jobs") };

// Only an admin says that an item is back.
permit (principal is Human, action == Action::"update.returnedAt", resource is Loan)
when { principal in resource.company.admin };

// Nothing else about a loan changes.
forbid (principal, action in [Action::"update.request", Action::"update.item", Action::"update.from", Action::"update.until"], resource is Loan);
