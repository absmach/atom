// ---- Items ----

@never("a member who is no admin adds, changes or removes an item")
@as("member")
permit (principal, action in [Action::"create", Action::"update", Action::"delete"], resource is Item);

@never("a member who is no admin reads an item's notes")
@as("member")
permit (principal, action == Action::"read.notes", resource is Item);

@never("times lent changes outside of an approval")
permit (principal, action == Action::"update.timesLent", resource is Item)
when { context.operation != "LoanRequest.approve" };

@always("an item starts at zero times lent")
permit (principal, action == Action::"create", resource is Item)
when { resource.timesLent == 0 };

// ---- Requests ----

@never("a member who is no admin reads somebody else's request")
@as("member")
permit (principal, action == Action::"read", resource is LoanRequest)
when { resource.borrower != principal };

@always("people ask for themselves, and a new request waits")
permit (principal, action == Action::"create", resource is LoanRequest)
when {
  resource.borrower == principal &&
  resource.status == RequestStatus::"waiting" &&
  !(resource has decidedBy) &&
  !(resource has note)
};

@always("only the borrower withdraws a request, and only while it waits")
permit (principal, action == Action::"delete", resource is LoanRequest)
when { resource.borrower == principal && resource.status == RequestStatus::"waiting" };

@never("what was asked for changes")
permit (principal, action in [Action::"update.item", Action::"update.borrower", Action::"update.from", Action::"update.until", Action::"update.reason"], resource is LoanRequest);

// ---- Decisions ----

@never("somebody approves or refuses their own request, an admin neither")
permit (principal, action in [Action::"approve", Action::"refuse"], resource is LoanRequest)
when { resource.borrower == principal };

@always("only an admin decides, and only on a request that waits")
permit (principal, action in [Action::"approve", Action::"refuse"], resource is LoanRequest)
when { principal in resource.company.admin && resource.status == RequestStatus::"waiting" };

@never("a request changes outside of a decision, or by its borrower")
permit (principal, action == Action::"update", resource is LoanRequest)
when {
  (context.operation != "LoanRequest.approve" && context.operation != "LoanRequest.refuse") ||
  resource.borrower == principal
};

// ---- Loans ----

@always("a loan is made by an approval, of the item and the end that were asked for, and never by its borrower")
permit (principal, action == Action::"create", resource is Loan)
when {
  context.operation == "LoanRequest.approve" &&
  principal in resource.company.admin &&
  resource.request.borrower != principal &&
  resource.item == resource.request.item &&
  resource.until == resource.request.until
};

@never("a member who is no admin reads somebody else's loan")
@as("member")
permit (principal is Human, action == Action::"read", resource is Loan)
when { resource.request.borrower != principal };

@never("a member who is no admin marks a loan as returned")
@as("member")
permit (principal is Human, action == Action::"update", resource is Loan);

@never("a person marks a loan as overdue, an admin neither")
permit (principal is Human, action == Action::"update.overdue", resource is Loan);

@never("the job marks a loan as returned")
permit (principal is ServiceAccount, action == Action::"update.returnedAt", resource is Loan);

@never("a loan is returned at a time still to come")
permit (principal is Human, action == Action::"update", resource is Loan)
when { resource has returnedAt && resource.returnedAt > context.now };

@never("a loan changes its item or its period")
permit (principal, action in [Action::"update.request", Action::"update.item", Action::"update.from", Action::"update.until"], resource is Loan);

@never("a loan is deleted")
permit (principal, action == Action::"delete", resource is Loan);
