import { Button } from "@atom/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
  DialogTrigger,
} from "@atom/ui/dialog";
import { Input } from "@atom/ui/input";
import { Label } from "@atom/ui/label";
import { Eye } from "lucide-react";
import * as React from "react";
import { useCaller } from "@/components/app-shell/console";
import { viewAs } from "@/lib/auth/session";

/** For a superadmin: read everything as this person for a while. */
export function ViewAs({ id, name }: { id: string; name: string }) {
  const { session } = useCaller();
  const [reason, setReason] = React.useState("");
  const [refused, setRefused] = React.useState<string | null>(null);
  const [asking, setAsking] = React.useState(false);
  if (!session.canViewAs || session.entityId === id) return null;

  async function start(event: React.FormEvent) {
    event.preventDefault();
    setAsking(true);
    setRefused(null);
    try {
      await viewAs(id, reason);
    } catch (caught) {
      setRefused(caught instanceof Error ? caught.message : "Not possible");
      setAsking(false);
    }
  }

  return (
    <Dialog>
      <DialogTrigger asChild>
        <Button variant="outline" size="sm" className="justify-self-start">
          <Eye data-icon="inline-start" />
          View as
        </Button>
      </DialogTrigger>
      <DialogContent>
        <form className="grid gap-4" onSubmit={start}>
          <DialogHeader>
            <DialogTitle>View as {name}</DialogTitle>
            <DialogDescription>
              For 15 minutes this browser reads the console and the app as they
              do, and can change nothing. They can see that you did, and why.
            </DialogDescription>
          </DialogHeader>
          <div className="grid gap-2">
            <Label htmlFor="view-as-reason">Reason</Label>
            <Input
              id="view-as-reason"
              required
              maxLength={500}
              placeholder="Such as a ticket number"
              value={reason}
              onChange={(e) => setReason(e.target.value)}
            />
            {refused ? (
              <p role="alert" className="text-sm text-destructive">
                {refused}
              </p>
            ) : null}
          </div>
          <DialogFooter>
            <Button type="submit" disabled={asking || !reason.trim()}>
              View as {name}
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}
