// What the issue pieces share: the issue pool, refreshing one issue, and
// the people and labels already in use.

import { useMemo } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { queryKeys, useIssues, useStatus } from "../../lib/queries";
import type { FieldPatch, IssueDto } from "../../lib/types";

// The PATCH contract is typed from the server's DTO. `epic` is being added
// to it; until the generated type catches up the field is sent through this
// widening so the menu can be wired now and typed later.
export type PatchWithEpic = FieldPatch & { epic?: string };

/** The bounded pool every picker reads: known aliases, known labels and the
 *  stories an issue can belong to. Closed issues count too — a label or a
 *  person is still "known" after their work is done. */
export function useIssuePool(): IssueDto[] {
  const issues = useIssues({ limit: 500 });
  return issues.data?.items ?? [];
}

/** The surfaces fetch an issue by whatever the route carried — usually the
 *  short ref — while the shared mutations invalidate by the ULID. Refresh
 *  the short-ref keys too, so a commit shows up without waiting for the
 *  live index event. */
export function useRefreshIssue(issue: IssueDto): () => void {
  const client = useQueryClient();
  return () => {
    for (const key of [issue.short_ref, issue.id]) {
      void client.invalidateQueries({ queryKey: queryKeys.issue(key) });
      void client.invalidateQueries({ queryKey: ["history", key] });
      void client.invalidateQueries({ queryKey: ["comments", key] });
    }
  };
}

export function useKnownPeople(): string[] {
  const pool = useIssuePool();
  const status = useStatus();
  return useMemo(() => {
    const set = new Set<string>();
    for (const issue of pool) {
      for (const alias of issue.assignees) set.add(alias);
      if (issue.reporter) set.add(issue.reporter);
    }
    if (status.data?.me) set.add(status.data.me);
    return [...set].sort();
  }, [pool, status.data?.me]);
}

export function useKnownLabels(): string[] {
  const pool = useIssuePool();
  return useMemo(() => {
    const set = new Set<string>();
    for (const issue of pool) for (const label of issue.labels) set.add(label);
    return [...set].sort();
  }, [pool]);
}
