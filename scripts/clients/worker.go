// A server that does jobs for the shop with the typed client: run by
// ../clients.mjs, which adds the labels to the models.
package main

import (
	"context"
	"errors"
	"fmt"
	"log"
	"os"
	"sync/atomic"
	"time"

	"example.com/shop/atom"
)

func must[T any](value T, err error) T {
	if err != nil {
		log.Fatal(err)
	}
	return value
}

func signedIn(ctx context.Context, name string) *atom.Atom {
	client := atom.New(atom.Config{URL: os.Args[1]})
	return client.As(must(client.SignIn(ctx, name, "atom-development")).Token)
}

func main() {
	ctx := context.Background()
	ana := signedIn(ctx, "Ana")
	client := ana.In(must(ana.Tenants(ctx))[0].ID)
	item := atom.ItemFields
	named := []atom.Filter[atom.Item]{item.Name.In("Chair", "Lamp")}
	items := must(client.Item.List(ctx, atom.Query[atom.Item]{Where: named})).Items

	// Ana is no printer.
	nothing := func(context.Context, *atom.TakenJob) error { return nil }
	err := ana.Work(ctx, atom.JobHandlers{PrintLabel: nothing}, atom.WorkOptions{})
	if no := (*atom.Error)(nil); !errors.As(err, &no) || no.Status != 403 {
		log.Fatalf("not refused: %v", err)
	}

	working, stop := context.WithCancel(ctx)
	wrong := make(chan string, 10)
	var now, most atomic.Int32
	print := func(ctx context.Context, job *atom.TakenJob) error {
		most.Store(max(most.Load(), now.Add(1)))
		label, err := job.Atom.Label.Get(ctx, job.ID, atom.LabelFields.Item)
		time.Sleep(200 * time.Millisecond)
		now.Add(-1)
		if err != nil {
			return err
		}
		if label.Copies == 0 {
			return atom.GiveUp(errors.New("no copies"))
		}
		text := fmt.Sprintf("%s x %d", label.ItemRecord().Name, label.Copies)
		_, err = job.Atom.Label.Update(ctx, job.ID, atom.LabelUpdate{Text: atom.Set(text)}, atom.RetryKey(job.Run))
		return err
	}
	over := make(chan error)
	go func() {
		over <- signedIn(ctx, "Ben").Work(working, atom.JobHandlers{PrintLabel: print}, atom.WorkOptions{
			AtOnce:  2,
			OnError: func(err error, job *atom.TakenJob) { wrong <- job.Name + ": " + err.Error() },
		})
	}()

	made := map[atom.ID]string{}
	for n := range int64(5) {
		of := items[n%2]
		label := must(client.Label.Create(ctx, atom.LabelCreate{Item: of.ID, Copies: n}))
		if n > 0 {
			made[label.ID] = fmt.Sprintf("%s x %d", of.Name, n)
		}
	}
	until := time.Now().Add(20 * time.Second)
	for id, expected := range made {
		for {
			label := must(client.Label.Get(ctx, id))
			if label.Text != nil && *label.Text == expected {
				break
			}
			if time.Now().After(until) {
				log.Fatalf("no %s", expected)
			}
			time.Sleep(50 * time.Millisecond)
		}
	}
	// It waits for more, and stops at once.
	time.Sleep(500 * time.Millisecond)
	stopped := time.Now()
	stop()
	if err := <-over; err != nil || time.Since(stopped) > 2*time.Second {
		log.Fatalf("after %s: %v", time.Since(stopped), err)
	}
	if said := <-wrong; said != "print_label: no copies" || len(wrong) > 0 || most.Load() != 2 {
		log.Fatalf("%s, %d more, %d at once", said, len(wrong), most.Load())
	}
	fmt.Println("4 labels printed, 1 given up")
}
