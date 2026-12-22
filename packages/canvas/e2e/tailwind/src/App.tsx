const cn = (...all: (string | false)[]) => all.filter(Boolean).join(" ");

export function App() {
  return (
    <main className="mx-auto grid w-[800px] gap-4 py-10" data-screen="home">
      <h1 id="title" className="text-2xl font-semibold">
        Orders
      </h1>
      <p id="note" className={cn("rounded-md p-2", "bg-soft")}>
        A note
      </p>
    </main>
  );
}
