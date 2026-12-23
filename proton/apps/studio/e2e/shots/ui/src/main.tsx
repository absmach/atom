import * as React from "react";
import { createRoot } from "react-dom/client";
import { list, type Row, SignedOut, signIn, signOut } from "./api";
import "./theme.css";

const said = (v: unknown) => String(v ?? "").replaceAll("_", " ");
const when = (v: unknown) =>
  new Date(Number(v) * 1000).toLocaleString("en-GB", {
    dateStyle: "medium",
    timeStyle: "short",
    timeZone: "UTC",
  });

function useRows(model: string, more?: object) {
  const [rows, setRows] = React.useState<Row[] | null>(null);
  const [error, setError] = React.useState<Error | null>(null);
  const key = JSON.stringify(more ?? {});
  React.useEffect(() => {
    list(model, JSON.parse(key)).then(setRows, (e: Error) => {
      setError(e);
      if (e instanceof SignedOut) dispatchEvent(new Event("signed-out"));
    });
  }, [model, key]);
  // Signing in is a page of its own, not a fault of this one.
  if (error instanceof SignedOut) return null;
  if (error) throw error;
  return rows;
}

function Businesses() {
  const rows = useRows("Business", { sort: { field: "name", desc: false } });
  if (!rows) return <p>Loading…</p>;
  return (
    <main data-screen="businesses">
      <h1>Find a business</h1>
      <table>
        <thead>
          <tr>
            <th data-field="name">Name</th>
            <th data-field="category">Kind</th>
            <th data-field="city">City</th>
          </tr>
        </thead>
        <tbody>
          {rows.map((b) => (
            <tr key={b.id}>
              <td>
                <a href={`/business/${b.id}`}>{said(b.name)}</a>
              </td>
              <td>
                <span className="badge">{said(b.category)}</span>
              </td>
              <td>{said(b.city)}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </main>
  );
}

function Business({ id }: { id: string }) {
  const found = useRows("Business", {
    filters: [{ field: "id", op: "eq", value: id }],
  });
  const services = useRows("Service", {
    filters: [{ field: "business", op: "eq", value: id }],
  });
  if (!found || !services) return <p>Loading…</p>;
  const [b] = found;
  if (!b) return <Nothing />;
  return (
    <main data-screen="business">
      <h1 data-field="name">{said(b.name)}</h1>
      <p>
        <span className="badge" data-field="category">
          {said(b.category)}
        </span>{" "}
        <span data-field="city">{said(b.city)}</span>
      </p>
      <p data-field="description">{said(b.description)}</p>
      <section className="card" data-part="Service">
        <h2>Services</h2>
        {services.map((s) => (
          <p key={s.id}>
            <strong>{said(s.name)}</strong> · {Number(s.duration) / 60} min · €
            {(Number(s.price) / 100).toFixed(2)}
          </p>
        ))}
      </section>
    </main>
  );
}

function Bookings() {
  const rows = useRows("Booking", {
    sort: { field: "startsAt", desc: false },
    joins: ["service"],
  });
  if (!rows) return <p>Loading…</p>;
  return (
    <main data-screen="bookings">
      <h1>Bookings</h1>
      <table>
        <thead>
          <tr>
            <th data-field="startsAt">Starts</th>
            <th data-field="service">Service</th>
            <th data-field="status">State</th>
            <th data-field="contactName">Guest</th>
          </tr>
        </thead>
        <tbody>
          {rows.map((b) => (
            <tr key={b.id}>
              <td>{when(b.startsAt)}</td>
              <td>{said(b["service.name"]) || "A service"}</td>
              <td>
                <span className="badge">{said(b.status)}</span>
              </td>
              <td>{said(b.contactName) || "Taken"}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </main>
  );
}

function Nothing() {
  return (
    <main data-screen="none">
      <h1>There is nothing here</h1>
    </main>
  );
}

function SignIn() {
  const [error, setError] = React.useState("");
  return (
    <form
      className="card signin"
      data-screen="sign-in"
      onSubmit={(e) => {
        e.preventDefault();
        const f = new FormData(e.currentTarget);
        signIn(String(f.get("who")), String(f.get("secret"))).then(
          () => location.reload(),
          (why: Error) => setError(why.message),
        );
      }}
    >
      <h1>Sign in</h1>
      <label>
        Name
        <input name="who" autoComplete="username" required />
      </label>
      <label>
        Password
        <input
          name="secret"
          type="password"
          autoComplete="current-password"
          required
        />
      </label>
      {error ? <p role="alert">{error}</p> : null}
      <button type="submit">Sign in</button>
    </form>
  );
}

class Guard extends React.Component<
  { children: React.ReactNode },
  { error?: Error }
> {
  state: { error?: Error } = {};
  static getDerivedStateFromError(error: Error) {
    return { error };
  }
  render() {
    const { error } = this.state;
    if (error) return <main role="alert">{error.message}</main>;
    return this.props.children;
  }
}

function Page() {
  const [out, setOut] = React.useState(false);
  React.useEffect(() => {
    const leave = () => setOut(true);
    addEventListener("signed-out", leave);
    return () => removeEventListener("signed-out", leave);
  }, []);
  const [, screen, id] = location.pathname.split("/");
  if (out) return <SignIn />;
  if (screen === "" || screen === "businesses") return <Businesses />;
  if (screen === "business" && id) return <Business id={id} />;
  if (screen === "bookings") return <Bookings />;
  return <Nothing />;
}

createRoot(document.getElementById("root") as HTMLElement).render(
  <Guard>
    <nav>
      <strong>Belgrade Services</strong>
      <a href="/businesses">Businesses</a>
      <a href="/bookings">Bookings</a>
      <button
        type="button"
        onClick={() => signOut().then(() => location.assign("/"))}
      >
        Sign out
      </button>
    </nav>
    <Page />
  </Guard>,
);
