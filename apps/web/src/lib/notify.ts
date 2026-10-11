// Being told, without looking, when another session or another machine
// finished something (ADR 0036). When a live frame arrives the page asks the
// server what arrived since the HEAD it last saw and — only when this browser
// opted in and the tab is not the one being looked at — raises one system
// notification. No service worker and no push service: a page on 127.0.0.1
// talking to its own server, which works the same on macOS, Linux and Windows.
//
// The choice is per browser and per workspace, never workspace data, so it
// lives in localStorage like the theme.

import { useCallback, useEffect, useRef, useState } from "react";
import { getArrivals } from "./api";
import type { ArrivalsDto } from "./types";
import { scopedKey } from "./workspace";

export const NOTIFY_KEY = scopedKey("dit.notify");

/** What one notification says, and which issue a click opens. */
export interface ArrivalNotice {
  title: string;
  body: string;
  issueId: string | null;
}

/** At most this many lines in a body; the rest are counted. */
const MAX_LINES = 4;

function handle(item: { number: number | null; short_ref: string }): string {
  return item.number === null ? item.short_ref : `#${item.number}`;
}

/** The notification for one batch of arrivals, or null when nothing in it is
 *  worth interrupting someone for: a finished issue, one that became ready, a
 *  comment. Field edits and new issues show on the board, not as a ping. */
export function noticeFor(arrivals: ArrivalsDto): ArrivalNotice | null {
  if (arrivals.reset) return null;
  if (arrivals.truncated) {
    return {
      title: "Many changes arrived",
      body: `${arrivals.commits} commits since you last looked`,
      issueId: null,
    };
  }
  const lines: { text: string; id: string }[] = [
    ...arrivals.finished.map((c) => ({
      text: `${handle(c)} ${c.title} — ${c.new_value ?? "done"} by ${c.author}`,
      id: c.id,
    })),
    ...arrivals.now_ready.map((r) => ({ text: `${handle(r)} ${r.title} is ready to pick`, id: r.id })),
    ...arrivals.comments.map((c) => {
      const first = c.body.split("\n").find((l) => l.trim() !== "")?.trim() ?? "";
      return { text: `${c.author} on ${handle(c)}: ${first.slice(0, 80)}`, id: c.id };
    }),
  ];
  const [head, ...rest] = lines;
  if (head === undefined) return null;
  // A click opens what can be picked up next, else what was finished.
  const opens = arrivals.now_ready[0]?.id ?? head.id;
  const shown = rest.slice(0, MAX_LINES - 1).map((l) => l.text);
  if (rest.length > shown.length) shown.push(`and ${rest.length - shown.length} more`);
  return { title: head.text, body: shown.join("\n"), issueId: opens };
}

type Storage = Pick<globalThis.Storage, "getItem" | "setItem" | "removeItem">;

function browserStorage(): Storage | null {
  try {
    return typeof window === "undefined" ? null : window.localStorage;
  } catch {
    return null;
  }
}

/** Whether this browser asked to be notified for this workspace. */
export function loadNotify(storage: Storage | null = browserStorage()): boolean {
  try {
    return storage?.getItem(NOTIFY_KEY) === "on";
  } catch {
    return false;
  }
}

export function saveNotify(on: boolean, storage: Storage | null = browserStorage()): void {
  try {
    if (on) storage?.setItem(NOTIFY_KEY, "on");
    else storage?.removeItem(NOTIFY_KEY);
  } catch {
    // A blocked or full localStorage only loses the remembered choice.
  }
}

export type NotifyPermission = NotificationPermission | "unsupported";

export function notifyPermission(): NotifyPermission {
  return typeof window === "undefined" || !("Notification" in window)
    ? "unsupported"
    : Notification.permission;
}

/** The Settings switch: on asks the browser's permission from the click that
 *  turned it on — browsers only show the prompt for a person's gesture. */
export function useNotifyPreference() {
  const [enabled, setEnabled] = useState(loadNotify);
  const [permission, setPermission] = useState<NotifyPermission>(notifyPermission);
  const enable = useCallback(async () => {
    if (notifyPermission() === "unsupported") return;
    const answer = await Notification.requestPermission();
    setPermission(answer);
    const on = answer === "granted";
    saveNotify(on);
    setEnabled(on);
  }, []);
  const disable = useCallback(() => {
    saveNotify(false);
    setEnabled(false);
  }, []);
  return { enabled: enabled && permission === "granted", permission, enable, disable };
}

/** Returns the callback to run on each live frame. `head` is the HEAD the
 *  page rendered from; `onOpen` opens an issue when a notification is
 *  clicked. Frames arriving while a request is out are folded into one. */
export function useArrivalNotices(
  head: string | null | undefined,
  onOpen: (id: string) => void,
): () => void {
  const since = useRef<string | null>(null);
  const busy = useRef(false);
  const again = useRef(false);
  const openRef = useRef(onOpen);
  openRef.current = onOpen;

  useEffect(() => {
    if (since.current === null && head) since.current = head;
  }, [head]);

  return useCallback(() => {
    const run = async (): Promise<void> => {
      if (!loadNotify() || notifyPermission() !== "granted" || since.current === null) return;
      const arrivals = await getArrivals(since.current);
      since.current = arrivals.head;
      if (document.visibilityState === "visible") return;
      const notice = noticeFor(arrivals);
      if (notice === null) return;
      const shown = new Notification(notice.title, { body: notice.body, tag: `dit-${arrivals.head}` });
      shown.onclick = () => {
        window.focus();
        if (notice.issueId) openRef.current(notice.issueId);
        shown.close();
      };
    };
    if (busy.current) {
      again.current = true;
      return;
    }
    busy.current = true;
    void (async () => {
      do {
        again.current = false;
        try {
          await run();
        } catch {
          // A missed notification is not worth an error on screen; the board
          // already refetched.
        }
      } while (again.current);
      busy.current = false;
    })();
  }, []);
}
