import { useState } from "react";
import { T, useGT } from "gt-react";

import { Button } from "../ui/button";
import {
  Dialog,
  DialogClose,
  DialogFooter,
  DialogHeader,
  DialogPanel,
  DialogPopup,
  DialogTitle,
} from "../ui/dialog";
import { Input } from "../ui/input";
import { Label } from "../ui/label";

// The popup unmounts when closed, so each open starts from the saved folder.
function SshDatabaseDirForm({
  databaseDir,
  onSave,
}: {
  readonly databaseDir: string;
  readonly onSave: (databaseDir: string) => Promise<boolean>;
}) {
  const gt = useGT();
  const [draft, setDraft] = useState(databaseDir);
  const [saving, setSaving] = useState(false);

  const save = async () => {
    if (saving) return;
    setSaving(true);
    const saved = await onSave(draft);
    // A saved dialog closes and unmounts; only a failure leaves it open.
    if (!saved) setSaving(false);
  };

  return (
    <form
      className="flex min-h-0 flex-col"
      onSubmit={(event) => {
        event.preventDefault();
        void save();
      }}
    >
      <DialogHeader>
        <DialogTitle>
          <T>Database folder</T>
        </DialogTitle>
      </DialogHeader>
      <DialogPanel>
        <div className="grid gap-1.5">
          <Label htmlFor="ssh-database-dir">
            <T>Database folder</T>
          </Label>
          <Input
            id="ssh-database-dir"
            value={draft}
            onChange={(event) => setDraft(event.target.value)}
            placeholder="~/.local/state/not3"
            disabled={saving}
            spellCheck={false}
            autoFocus
          />
          <p className="text-sm text-muted-foreground">
            {gt`Leave empty to keep the databases in the server's data folder. Set a local-disk folder when that folder is on a network file system.`}
          </p>
          <p className="text-sm text-muted-foreground">
            <T>The server restarts with the new folder when it next connects.</T>
          </p>
        </div>
      </DialogPanel>
      <DialogFooter>
        <DialogClose render={<Button type="button" variant="outline" />}>
          <T>Cancel</T>
        </DialogClose>
        <Button type="submit" disabled={saving}>
          {saving ? gt`Saving…` : gt`Save`}
        </Button>
      </DialogFooter>
    </form>
  );
}

/** Edits the folder on an SSH host where the server keeps its SQLite files. */
export function SshDatabaseDirDialog({
  open,
  onOpenChange,
  databaseDir,
  onSave,
}: {
  readonly open: boolean;
  readonly onOpenChange: (open: boolean) => void;
  readonly databaseDir: string;
  /** Resolves with whether the folder was saved. */
  readonly onSave: (databaseDir: string) => Promise<boolean>;
}) {
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogPopup className="max-w-md">
        <SshDatabaseDirForm
          databaseDir={databaseDir}
          onSave={async (next) => {
            const saved = await onSave(next);
            if (saved) onOpenChange(false);
            return saved;
          }}
        />
      </DialogPopup>
    </Dialog>
  );
}
