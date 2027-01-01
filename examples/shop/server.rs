//! Atom with the shop's operation inside, as a function of Rust: the same one
//! as operations/reserve.ts. In proton.toml, give `Item.reserve` the handler
//! `native:Item.reserve`, then from the root of the repository:
//!
//! ```sh
//! ATOM_APP_DIR=examples/shop cargo run -p atom --example shop
//! ```
//!
//! What a caller sends and gets is the same, and so are the rules.

use atom::program::{Atom, Context, Fault};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

#[derive(Deserialize)]
struct Reserve {
    quantity: i64,
    note: Option<String>,
}

#[derive(Deserialize)]
struct Settings {
    #[serde(rename = "APP_MAX_PER_RESERVATION")]
    max_per_reservation: i64,
}

/// As `result` in proton.toml.
#[derive(Serialize)]
struct Reserved {
    reservation: Uuid,
    total: i64,
    remaining: i64,
}

async fn reserve(ctx: Context, input: Reserve) -> Result<Reserved, Fault> {
    if input.quantity <= 0 {
        return Err(Fault::invalid("quantity must be more than 0"));
    }
    let most = ctx.settings::<Settings>()?.max_per_reservation;
    if input.quantity > most {
        return Err(Fault::invalid(format!("at most {most} at a time")));
    }
    let item = ctx.get("Item", ctx.target()).await?;
    let stock = item.int("stock")?;
    if stock < input.quantity {
        return Err(Fault::invalid(format!("only {stock} left")));
    }
    let total = (item.int("price")?.checked_mul(input.quantity))
        .ok_or_else(|| Fault::invalid("that is too much"))?;

    let less = json!({ "stock": { "add": -input.quantity } });
    ctx.update("Item", ctx.target(), &less, item.revision())
        .await?;
    let reservation = json!({
        "item": ctx.target(),
        "owner": ctx.caller(),
        "quantity": input.quantity,
        "total": total,
        "note": input.note,
    });
    Ok(Reserved {
        reservation: ctx.create("Reservation", &reservation).await?,
        total,
        remaining: stock - input.quantity,
    })
}

fn main() -> anyhow::Result<()> {
    Atom::new().operation("Item.reserve", reserve).run()
}
