import { describe, expect, it } from "vitest";
import { pathSegment, slugForTitle, slugify } from "./slug";

// The same cases as `dit_model::ids::tests` — the browser and the server
// must name a page identically.
describe("slugify", () => {
  it("keeps letters and digits and dashes the rest", () => {
    expect(slugify("Checkout: the shopper's way", 80)).toBe("checkout-the-shopper-s-way");
    expect(slugify("  --Hello__World 2 --  ", 80)).toBe("hello-world-2");
    expect(slugify("Café Menu", 80)).toBe("caf-menu");
    expect(slugify("???", 80)).toBe("");
  });

  it("cuts at the bound and never ends in a dash", () => {
    expect(slugify("abc def", 4)).toBe("abc");
    expect(slugify("abc def", 5)).toBe("abc-d");
    expect(slugify("a".repeat(200), 60)).toHaveLength(60);
    expect(slugify("ab ".repeat(100), 60)).toBe("ab-".repeat(20).replace(/-+$/, ""));
  });

  it("never lowercases a non-ASCII letter into an ASCII one", () => {
    // "İ".toLowerCase() is "i̇" in JavaScript; the server drops it.
    expect(slugify("İstanbul", 80)).toBe("stanbul");
  });
});

describe("a page from a template", () => {
  it("takes its file name from the title the way the server does", () => {
    expect(slugForTitle("Checkout: the shopper's way")).toBe("checkout-the-shopper-s-way");
    expect(slugForTitle("  Q3 — Plan  ")).toBe("q3-plan");
    expect(slugForTitle("!!!")).toBe("");
  });
});

describe("a typed name in the docs tree", () => {
  it("keeps dots and underscores, drops a trailing .md", () => {
    expect(pathSegment("API_v2.notes")).toBe("api_v2.notes");
    expect(pathSegment("  My Page.md ")).toBe("my-page");
    expect(pathSegment("--x--")).toBe("x");
  });
});
