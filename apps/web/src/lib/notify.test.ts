import { describe, expect, it } from "vitest";
import { NOTIFY_KEY, loadNotify, noticeFor, saveNotify } from "./notify";
import type { ArrivalsDto } from "./types";

const empty: ArrivalsDto = {
  since: "a".repeat(40),
  head: "b".repeat(40),
  commits: 1,
  reset: false,
  truncated: false,
  created: [],
  finished: [],
  claims: [],
  changes: [],
  comments: [],
  now_ready: [],
};

const change = (number: number | null, title: string, author = "farid-mac") => ({
  id: `ID${title}`,
  short_ref: "J2XJ2ZK",
  number,
  title,
  field: "status",
  old_value: "in_progress",
  new_value: "done",
  author,
  commit_sha: "c".repeat(40),
});

describe("noticeFor", () => {
  it("says nothing for edits and new issues alone", () => {
    expect(noticeFor({ ...empty, changes: [change(1, "API")], created: [change(2, "UI")] })).toBeNull();
    expect(noticeFor(empty)).toBeNull();
  });

  it("names what finished and opens what became ready", () => {
    const notice = noticeFor({
      ...empty,
      finished: [change(1, "API endpoint")],
      now_ready: [{ id: "IDpage", short_ref: "92T38RA", number: 2, title: "UI page" }],
    });
    expect(notice).toEqual({
      title: "#1 API endpoint — done by farid-mac",
      body: "#2 UI page is ready to pick",
      issueId: "IDpage",
    });
  });

  it("uses the short ref when there is no number, and quotes a comment's first line", () => {
    const notice = noticeFor({
      ...empty,
      comments: [
        { id: "IDx", short_ref: "92T38RA", number: null, title: "UI", author: "farid-pc", body: "\nLive now.\nmore" },
      ],
    });
    expect(notice?.title).toBe("farid-pc on 92T38RA: Live now.");
    expect(notice?.issueId).toBe("IDx");
  });

  it("counts what does not fit", () => {
    const finished = [1, 2, 3, 4, 5, 6].map((n) => change(n, `T${n}`));
    const body = noticeFor({ ...empty, finished })?.body.split("\n") ?? [];
    expect(body).toHaveLength(4);
    expect(body[3]).toBe("and 2 more");
  });

  it("stays quiet on a reset and counts a long absence", () => {
    expect(noticeFor({ ...empty, reset: true, finished: [change(1, "A")] })).toBeNull();
    expect(noticeFor({ ...empty, truncated: true, commits: 250 })?.body).toBe(
      "250 commits since you last looked",
    );
  });
});

describe("the notify preference", () => {
  it("is off until saved on, and survives a garbled store", () => {
    const store = new Map<string, string>();
    const storage = {
      getItem: (k: string) => store.get(k) ?? null,
      setItem: (k: string, v: string) => void store.set(k, v),
      removeItem: (k: string) => void store.delete(k),
    };
    expect(loadNotify(storage)).toBe(false);
    saveNotify(true, storage);
    expect(loadNotify(storage)).toBe(true);
    store.set(NOTIFY_KEY, "garbage");
    expect(loadNotify(storage)).toBe(false);
    saveNotify(false, storage);
    expect(store.has(NOTIFY_KEY)).toBe(false);
  });
});
