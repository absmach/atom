// What the typed client must not change or leave out: run by ../clients.mjs.
package main

import (
	"context"
	"fmt"
	"log"
	"os"
	"slices"

	"example.com/shop/atom"
)

func must[T any](value T, err error) T {
	if err != nil {
		log.Fatal(err)
	}
	return value
}

func main() {
	ctx := context.Background()
	client := atom.New(atom.Config{URL: os.Args[1]})
	client = client.As(must(client.SignIn(ctx, "Ana", "atom-development")).Token)
	shops := must(client.Tenants(ctx))
	ids := map[atom.ID]bool{}
	for _, shop := range shops {
		ids[shop.ID] = true
	}
	if len(ids) != 121 {
		log.Fatalf("%d shops", len(ids))
	}
	client = client.In(shops[0].ID)

	// Whole numbers next to each other that a float does not tell apart.
	const large = int64(1) << 54
	for n := range int64(3) {
		must(client.Item.Create(ctx, atom.ItemCreate{Name: "Dearer", Price: large + n, Stock: 1}))
	}
	item := atom.ItemFields
	dearer := []atom.Filter[atom.Item]{item.Price.Ge(large)}
	next := large
	for one, err := range client.Item.All(ctx, atom.Query[atom.Item]{Where: dearer, Sort: item.Price.Asc(), Limit: 1}) {
		if must(one, err).Price != next {
			log.Fatalf("%d and not %d", one.Price, next)
		}
		next++
	}
	if next != large+3 {
		log.Fatalf("the last is %d", next-1)
	}
	groups := must(client.Item.Summary(ctx, atom.SummaryOf[atom.Item]{Where: dearer, By: []atom.Grouping[atom.Item]{item.Price}}))
	for _, group := range groups {
		if price, ok := group.By["price"].(int64); !ok || price < large || price >= next || group.Count != 1 {
			log.Fatalf("%v: %d", group.By["price"], group.Count)
		}
	}

	// What a row's buttons need comes with the list, as a check of each says it.
	// An empty question has an empty answer for each, and none has none.
	for _, buttons := range [][]string{{"update", "delete"}, {}, nil} {
		page := must(client.Item.List(ctx, atom.Query[atom.Item]{Actions: buttons}))
		if (page.Allowed == nil) != (buttons == nil) {
			log.Fatalf("asked %v: %v", buttons, page.Allowed)
		}
		for _, one := range page.Items {
			may := []string{}
			for _, button := range buttons {
				if must(client.Item.Check(ctx, one.ID, button)) {
					may = append(may, button)
				}
			}
			if said, ok := page.Allowed[one.ID]; ok != (buttons != nil) || !slices.Equal(said, may) {
				log.Fatalf("asked %v of %s: %v and not %v", buttons, one.ID, said, may)
			}
		}
	}

	reservation := atom.ReservationFields
	page := must(client.Reservation.List(ctx, atom.Query[atom.Reservation]{
		Fields: []atom.Named[atom.Reservation]{atom.Through(reservation.Item, item.Name)}, Limit: 1,
	}))
	if of := page.Items[0].ItemRecord(); of == nil || of.Name != "Lamp" {
		log.Fatalf("the item of a reservation: %v", of)
	}
	fmt.Println("nothing changed, nothing left out")
}
