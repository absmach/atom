// Everyone in the team reads what is shared. A draft is its author's.
permit (principal, action == Action::"read", resource is Note)
when {
  principal in resource.team.member &&
  (resource.shared || resource.author == principal)
};

// Whoever writes a note is its author, and the only one to change it.
permit (principal, action in [Action::"create", Action::"update"], resource is Note)
when { principal in resource.team.member && resource.author == principal };

// Its author may delete it, and so may an admin who can read it.
permit (principal, action == Action::"delete", resource is Note)
when {
  principal in resource.team.member &&
  (resource.author == principal ||
   (principal in resource.team.admin && resource.shared))
};
