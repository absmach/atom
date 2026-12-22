import { useState } from "react";
import { Button, Head } from "./kit";

const ROWS = ["One", "Two", "Three"];

export function App() {
  const [pressed, setPressed] = useState(0);
  const open = true;
  return (
    <main className="wide" data-screen="home">
      <Head title="Favorites">
        <Button className="btn" onClick={() => setPressed(pressed + 1)}>
          Add a favorite
        </Button>
      </Head>
      <p id="first">First words</p>
      {open && <p id="second">Second words</p>}
      <section id="card" className="card">
        In a card
      </section>
      <p id="count">Pressed {pressed}</p>
      <ul className="items">
        {ROWS.map((r) => (
          <li key={r}>
            <b>{r}</b> <i>row</i>
          </li>
        ))}
      </ul>
    </main>
  );
}
