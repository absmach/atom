import { Button } from "@atom/ui/button";
import { Input } from "@atom/ui/input";
import * as React from "react";
import { giveToken, REFUSED, token } from "./server";
import { endSplash } from "./splash";

/** Studio, once it has a token the server takes; until then, how to get one.
 * This asks the server nothing. */
export function Gate({ children }: { children: React.ReactNode }) {
  const [refused, setRefused] = React.useState(false);
  React.useEffect(() => {
    const on = () => setRefused(true);
    window.addEventListener(REFUSED, on);
    return () => window.removeEventListener(REFUSED, on);
  }, []);
  if (token && !refused) return children;
  return <NoToken refused={refused} />;
}

function NoToken({ refused }: { refused: boolean }) {
  const [said, setSaid] = React.useState("");
  const [wrong, setWrong] = React.useState(false);
  React.useEffect(() => {
    endSplash();
  }, []);
  return (
    <main className="grid min-h-svh place-items-center bg-background p-6">
      <form
        className="grid w-full max-w-lg gap-4"
        onSubmit={(e) => {
          e.preventDefault();
          setWrong(!giveToken(said));
        }}
      >
        <h1 className="text-xl font-semibold tracking-tight">
          {refused
            ? "This Studio was started again"
            : "Open Studio from its address"}
        </h1>
        <p className="text-sm text-muted-foreground">
          {refused
            ? "The address this page was opened with belongs to an earlier run of Proton. "
            : "Only the address Proton prints opens this Studio, so that no other page on this machine can. "}
          Run <code className="font-mono text-foreground">atom serve</code> in
          the project&apos;s folder and open the address it prints, or paste it
          here.
        </p>
        <div className="flex gap-2">
          <Input
            aria-label="The address Proton printed"
            placeholder="http://127.0.0.1:…/#token=…"
            value={said}
            onChange={(e) => {
              setSaid(e.target.value);
              setWrong(false);
            }}
            autoFocus
          />
          <Button type="submit" disabled={!said.trim()}>
            Open
          </Button>
        </div>
        {wrong ? (
          <p role="alert" className="text-sm text-destructive">
            That has no token in it: paste the whole address.
          </p>
        ) : null}
      </form>
    </main>
  );
}
