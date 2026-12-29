import { afterEach, describe, expect, it } from "vitest";
import { aliasFrom, readArrival } from "./TeamGate";

const TOKEN = "a".repeat(64);

describe("readArrival", () => {
  afterEach(() => window.history.replaceState(null, "", "/"));

  it("reads a setup or an invite link and scrubs the token from the address bar", () => {
    window.history.replaceState(null, "", `/w/acme/#/join/${TOKEN}`);
    expect(readArrival()).toEqual({ kind: "join", token: TOKEN });
    expect(window.location.hash).toBe("");
    expect(window.location.pathname).toBe("/w/acme/");

    window.history.replaceState(null, "", `/#/setup/${TOKEN}`);
    expect(readArrival()).toEqual({ kind: "setup", token: TOKEN });

    window.history.replaceState(null, "", `/#/reset/${TOKEN}`);
    expect(readArrival()).toEqual({ kind: "reset", token: TOKEN });
    expect(window.location.hash).toBe("");
  });

  it("treats anything else as a sign-in and leaves the URL alone", () => {
    for (const hash of ["", "#/board", "#/join/short", `#/join/${"G".repeat(64)}`]) {
      window.history.replaceState(null, "", `/${hash}`);
      expect(readArrival()).toEqual({ kind: "sign-in" });
      expect(window.location.hash).toBe(hash);
    }
  });
});

describe("aliasFrom", () => {
  it("makes an alias the server accepts from a name", () => {
    expect(aliasFrom("Dina Putri")).toBe("dina-putri");
    expect(aliasFrom("  Ömer  O'Neil ")).toBe("omer-o-neil");
    expect(aliasFrom("!!!")).toBe("");
  });
});
