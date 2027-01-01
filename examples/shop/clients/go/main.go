// A morning in the shop, from a program of its own. With `atom run
// examples/shop` going, and the address it prints:
//
//	go run . http://localhost:8080
package main

import (
	"context"
	"errors"
	"fmt"
	"log"
	"os"
	"sync"

	"example.com/shop/atom"
)

func signedIn(ctx context.Context, url, name string) (*atom.Atom, error) {
	client := atom.New(atom.Config{URL: url})
	signed, err := client.SignIn(ctx, name, "atom-development")
	if err != nil {
		return nil, err
	}
	client = client.As(signed.Token)
	shops, err := client.Tenants(ctx)
	if err != nil || len(shops) == 0 {
		return nil, fmt.Errorf("%s is in no shop: %w", name, err)
	}
	return client.In(shops[0].ID), nil
}

// rename gives an item another name. Whoever changed it meanwhile keeps what
// they did.
func rename(ctx context.Context, client *atom.Atom, id atom.ID, to func(string) string) error {
	for {
		item, err := client.Item.Get(ctx, id)
		if err != nil || item == nil {
			return err
		}
		change := atom.ItemUpdate{Name: atom.Set(to(item.Name))}
		_, err = client.Item.Update(ctx, id, item.Version, change)
		var no *atom.Error
		if errors.As(err, &no) && no.Revision != nil {
			// Someone was faster: look again at what is there now.
			continue
		}
		return err
	}
}

func morning(ctx context.Context, url string) error {
	ana, err := signedIn(ctx, url, "Ana")
	if err != nil {
		return err
	}
	ben, err := signedIn(ctx, url, "Ben")
	if err != nil {
		return err
	}

	// What is running out, with only what is needed of it.
	item := atom.ItemFields
	page, err := ana.Item.List(ctx, atom.Query[atom.Item]{
		Where:  []atom.Filter[atom.Item]{item.Stock.Lt(10)},
		Sort:   item.Stock.Asc(),
		Fields: []atom.Named[atom.Item]{item.Name, item.Stock},
	})
	if err != nil {
		return err
	}
	for _, i := range page.Items {
		fmt.Printf("%s: %d left\n", i.Name, i.Stock)
	}

	mug, err := ana.Item.Create(ctx, atom.ItemCreate{Name: "Mug", Price: 900, Stock: 5})
	if err != nil {
		return err
	}
	var both sync.WaitGroup
	for _, to := range []string{"Blue %s", "%s, 300 ml"} {
		both.Go(func() {
			if err := rename(ctx, ana, mug.ID, func(n string) string { return fmt.Sprintf(to, n) }); err != nil {
				log.Print(err)
			}
		})
	}
	both.Wait()
	now, err := ana.Item.Get(ctx, mug.ID)
	if err != nil {
		return err
	}
	fmt.Println("renamed twice at once:", now.Name)

	// Ben may not write the stock, but he may reserve.
	reserved, err := ben.Item.Reserve(ctx, mug.ID, atom.ItemReserve{Quantity: 2})
	if err != nil {
		return err
	}
	made, err := ben.Reservation.Get(ctx, reserved.Reservation, atom.ReservationFields.Item)
	if err != nil {
		return err
	}
	fmt.Printf("reserved %d of %s for %d, %d left\n", made.Quantity, made.ItemRecord().Name, made.Total, reserved.Remaining)

	// More than there is, and more than anyone may take at once.
	for _, quantity := range []int64{4, 50} {
		_, err = ben.Item.Reserve(ctx, mug.ID, atom.ItemReserve{Quantity: quantity})
		fmt.Printf("%d more: %v\n", quantity, err)
	}
	var no *atom.Error
	if err := ben.Item.Delete(ctx, mug.ID, 1); errors.As(err, &no) {
		fmt.Println("Ben deletes it:", no.Status)
	}

	for i, err := range ana.Item.All(ctx, atom.Query[atom.Item]{Sort: item.Name.Asc(), Limit: 2}) {
		if err != nil {
			return err
		}
		fmt.Printf("%s: %d\n", i.Name, i.Stock)
	}
	fields := atom.ReservationFields
	all, err := ana.Reservation.Summary(ctx, atom.SummaryOf[atom.Reservation]{
		Of: []atom.Measure[atom.Reservation]{atom.Sum(fields.Quantity), atom.Sum(fields.Total)},
	})
	if err != nil {
		return err
	}
	fmt.Printf("%d reservations, %d in all\n", all[0].Count, *all[0].Sum["total"])
	return nil
}

func main() {
	url := "http://localhost:8080"
	if len(os.Args) > 1 {
		url = os.Args[1]
	}
	if err := morning(context.Background(), url); err != nil {
		log.Fatal(err)
	}
}
