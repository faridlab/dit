import { describe, expect, it } from "vitest";

// Every source file's text, read at build time.
const sources = import.meta.glob("../**/*.{ts,tsx}", {
  query: "?raw",
  import: "default",
  eager: true,
}) as Record<string, string>;

// Keys are relative to this file, so the client itself is `./api.ts`.
const CLIENT = "./api.ts";

describe("the API client", () => {
  it("is the only module that calls fetch", () => {
    const callers = Object.entries(sources)
      .filter(([path]) => path !== CLIENT && !/\.test\.tsx?$/.test(path))
      .filter(([, text]) => /(^|[^.\w])fetch\(/m.test(text))
      .map(([path]) => path);
    expect(callers).toEqual([]);
  });

  it("reads the whole source tree", () => {
    // A glob that matched nothing would pass the rule above forever.
    expect(Object.keys(sources)).toContain(CLIENT);
    expect(Object.keys(sources).length).toBeGreaterThan(50);
  });
});
