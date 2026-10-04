// The step's operation picker: an operation from the catalogue, or a new
// request typed as a method and a path.

import { useState } from "react";
import * as Dialog from "@radix-ui/react-dialog";
import { cn } from "../../../lib/cn";
import type { MorseOperationDto, MorseSpecDto } from "../../../lib/types";
import { Verb } from "../common";

/** Point a step at another operation of its spec: a search over the
 *  catalogue instead of editing `operation:` in the fence by hand. */
export function OperationPicker({
  spec,
  current,
  onPick,
}: {
  spec: MorseSpecDto;
  current: string;
  onPick: (op: MorseOperationDto) => void;
}) {
  const [open, setOpen] = useState(false);
  const [q, setQ] = useState("");
  const needle = q.trim().toLowerCase();
  const shown = spec.operations
    .filter(
      (o) =>
        !needle ||
        o.operation_id.toLowerCase().includes(needle) ||
        o.path.toLowerCase().includes(needle) ||
        (o.summary ?? "").toLowerCase().includes(needle),
    )
    .slice(0, 200);
  return (
    <Dialog.Root open={open} onOpenChange={setOpen}>
      <Dialog.Trigger asChild>
        <button type="button" className="mw-btn sm" title="Point this step at another operation of the spec">
          Change operation
        </button>
      </Dialog.Trigger>
      <Dialog.Portal>
        <Dialog.Overlay className="mw-scrim" />
        <Dialog.Content className="mw-dlg" aria-describedby={undefined}>
          <Dialog.Title className="mw-dlg-h">Which operation does this step call?</Dialog.Title>
          <div className="mw-dlg-b">
            <div className="mw-fld">
              <input
                autoFocus
                aria-label="Search operations"
                placeholder={`Search ${spec.operations.length} operations of ${spec.id} — id, path or summary`}
                value={q}
                onChange={(e) => setQ(e.target.value)}
              />
            </div>
            <div className="mw-oppick">
              {shown.map((o) => (
                <button
                  key={o.operation_id}
                  type="button"
                  className={cn("mw-oprow", o.operation_id === current && "on")}
                  onClick={() => {
                    onPick(o);
                    setOpen(false);
                  }}
                >
                  <Verb method={o.method} wide />
                  <span className="mw-mono">{o.path}</span>
                  <span className="sum">{o.summary ?? o.operation_id}</span>
                </button>
              ))}
              {shown.length === 0 ? <p className="mw-hint">No operation matches.</p> : null}
            </div>
          </div>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
