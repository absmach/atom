#!/bin/bash
# Stands in for a coding agent while the guide's pictures are taken: it
# answers the wizard, does one request, and in a terminal says what it is.
say() {
  printf '%s\n' "$1" | sed 's/\\/\\\\/g; s/"/\\"/g' | tr -d '\n' |
    sed 's/.*/{"type":"assistant","message":{"content":[{"type":"text","text":"&"}]}}\n/'
  echo '{"type":"result","is_error":false}'
}
case "$*" in
*"Draft the plan"*)
  say '{"app":"A library where members borrow books and librarians look after the shelves.","records":["Book: title, author, shelf, how many copies","Loan: book, member, due date, returned","Reservation: book, member, when it was asked for"],"access":["Librarian: adds and changes books, sees every loan","Member: sees every book, their own loans and reservations"],"never":["A member never sees what another member borrowed","Nobody changes a loan after the book is returned"],"parts":[]}'
  ;;
*"how bookings work"*)
  echo '{"type":"system","subtype":"init","session_id":"s1"}'
  echo 'A client books a free slot, and may cancel it up to 30 minutes before it starts.' >bookings.md
  say 'I wrote `bookings.md`: who books, who may cancel, and until when. The access rules are as they were.'
  ;;
*--print*)
  say '{"questions":[{"question":"Who may lend a book?","options":["Only librarians","Members, by themselves","Both"]},{"question":"How long is a loan?","options":["Two weeks","Four weeks","The librarian decides"]},{"question":"May members see who has a book?","options":["Never","Only that it is lent","Yes"]}]}'
  ;;
*)
  echo "This is the agent's own terminal, in the project's folder."
  echo "Type here as you would in any terminal."
  exec cat
  ;;
esac
