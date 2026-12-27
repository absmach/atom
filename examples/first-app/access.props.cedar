// What must hold whatever the rules become: `proton prove` tries every case.

@never("nobody changes a note that somebody else wrote")
permit (principal, action == Action::"update", resource is Note)
when { resource.author != principal };
