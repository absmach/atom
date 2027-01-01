// What the Go client lets a program write, and, in the lines marked "refused",
// what it must not: compiled, and never run, by types.mjs. The app is
// examples/lending.
package main

import (
	"context"
	"time"

	"example.com/lending/atom"
)

var (
	ctx     = context.Background()
	client  = atom.New(atom.Config{})
	loan    = atom.LoanFields
	item    = atom.ItemFields
	request = atom.LoanRequestFields
)

func main() {
	now := atom.TimeOf(time.Now())
	page, _ := client.Loan.List(ctx, atom.Query[atom.Loan]{
		Where:  []atom.Filter[atom.Loan]{loan.Until.Lt(now), loan.ReturnedAt.IsNull(), atom.Through(loan.Item, item.Name).Eq("Lamp")},
		Sort:   loan.Until.Desc(),
		Fields: []atom.Named[atom.Loan]{loan.From, atom.Through(loan.Item, item.SerialNumber)},
		Joins:  []atom.Joining[atom.Loan]{loan.Item, loan.Request},
	})
	_ = page.Items[0].From.Time().Add(time.Hour)
	client.Loan.Summary(ctx, atom.SummaryOf[atom.Loan]{
		By:   []atom.Grouping[atom.Loan]{loan.Item, atom.Through(loan.Item, item.Category)},
		Of:   []atom.Measure[atom.Loan]{atom.Min(loan.Until), atom.Sum(atom.Through(loan.Item, item.TimesLent))},
		Sort: atom.Min(loan.Until).Desc(),
	})
	items, _ := client.Item.List(ctx, atom.Query[atom.Item]{Sets: []atom.OwnSetOf[atom.Item]{item.Tags}, Actions: []string{"update"}})
	var _ []atom.ID = items.Items[0].Tags
	var _ []string = items.Allowed[items.Items[0].ID]
	client.Item.Update(ctx, "id", 1, atom.ItemUpdate{TimesLent: atom.Add(1), Notes: atom.Null[string](), Name: atom.Set("a")})
	client.Loan.Update(ctx, "id", 1, atom.LoanUpdate{ReturnedAt: atom.Set(now)})

	// It may be empty, and nothing is added to that.
	_ = atom.LoanUpdate{ReturnedAt: atom.Add(1)} // refused
	// The end of a time that must not overlap another.
	_ = atom.LoanUpdate{Until: atom.Add(1)} // refused
	// A new record holds nothing to add to.
	_ = atom.ItemCreate{TimesLent: atom.Add(1)}    // refused
	_ = atom.ItemUpdate{Name: atom.Null[string]()} // refused
	_ = atom.ItemUpdate{Name: atom.Set(5)}         // refused
	// Fields of another model.
	_ = atom.Query[atom.Loan]{Fields: []atom.Named[atom.Loan]{item.SerialNumber}}          // refused
	_ = atom.Query[atom.Loan]{Where: []atom.Filter[atom.Loan]{item.Name.Eq("a")}}          // refused
	_ = atom.Query[atom.Loan]{Sort: item.Name.Asc()}                                       // refused
	_ = atom.SummaryOf[atom.Loan]{Of: []atom.Measure[atom.Loan]{atom.Sum(item.TimesLent)}} // refused
	client.Loan.List(ctx, atom.Query[atom.Item]{})                                         // refused
	_ = atom.Query[atom.Loan]{Sets: []atom.OwnSetOf[atom.Loan]{item.Tags}}                 // refused
	_ = atom.Through(loan.Item, request.Reason)                                            // refused
	// A list is sorted by the record's own fields.
	_ = atom.Through(loan.Item, item.Name).Asc()                           // refused
	_ = atom.Query[atom.Loan]{Joins: []atom.Joining[atom.Loan]{loan.From}} // refused
	_ = atom.Sum(loan.Until)                                               // refused
	_ = atom.Min(item.Name)                                                // refused
	_ = loan.Until.Lt("a")                                                 // refused

	// A job for a server, and not one that Atom runs.
	client.Work(ctx, atom.JobHandlers{Photograph: func(ctx context.Context, job *atom.TakenJob) error {
		_, err := job.Atom.Item.Get(ctx, job.ID)
		return err
	}}, atom.WorkOptions{AtOnce: 4})
	_ = atom.JobHandlers{MarkOverdue: nil} // refused
}
