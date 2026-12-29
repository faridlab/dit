import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { App } from "./App";

// The workspace itself is not what is tested here; the way in is.
vi.mock("./components/AppShell", () => ({ AppShell: () => <div>The workspace</div> }));

const TOKEN = "a".repeat(64);
const OTHER = "b".repeat(64);
const DINA = { alias: "dina", name: "Dina", role: "member" };

/** A team server; `me` is who the tab is signed in as. Records what is sent. */
function teamServer(me: typeof DINA | null) {
  const sent: { path: string; body: unknown }[] = [];
  vi.stubGlobal(
    "fetch",
    vi.fn((input: RequestInfo | URL, init?: RequestInit) => {
      const path = new URL(String(input), "http://localhost").pathname;
      if (init?.body) sent.push({ path, body: JSON.parse(String(init.body)) });
      const ok = me !== null || path.endsWith("/api/auth/reset");
      return Promise.resolve(
        new Response(JSON.stringify(ok ? DINA : { error: "sign in to continue", sign_in: true }), {
          status: ok ? 200 : 401,
          headers: { "content-type": "application/json" },
        }),
      );
    }),
  );
  return sent;
}

let host: HTMLDivElement;
let root: Root;

const settle = () => act(async () => new Promise((done) => setTimeout(done, 20)));

async function open(hash: string) {
  window.history.replaceState(null, "", `/w/acme/${hash}`);
  host = document.body.appendChild(document.createElement("div"));
  root = createRoot(host);
  act(() => root.render(<App />));
  await settle();
}

/** What pasting a link into the address bar of an open tab does. */
async function paste(hash: string) {
  window.location.hash = hash;
  await settle();
}

describe("a link opened in a tab where DIT is already open", () => {
  beforeEach(() => {
    vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
    vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener() {}, removeEventListener() {} }));
    window.sessionStorage.clear();
  });
  afterEach(() => {
    act(() => root.unmount());
    host.remove();
    vi.unstubAllGlobals();
    window.history.replaceState(null, "", "/");
  });

  for (const [who, me, before] of [
    ["signed out", null, "Sign in to DIT"],
    ["signed in", DINA, "The workspace"],
  ] as const) {
    it(`opens the form and keeps no token in the address bar, ${who}`, async () => {
      teamServer(me);
      await open("#/board");
      expect(host.textContent).toContain(before);

      const entries = window.history.length;
      for (const [link, title] of [
        [`#/reset/${TOKEN}`, "Choose a new password"],
        [`#/join/${TOKEN}`, "Join DIT"],
      ] as const) {
        await paste(link);
        expect(host.textContent).toContain(title);
        expect(window.location.href).not.toContain(TOKEN);
        expect(window.location.pathname).toBe("/w/acme/");
      }
      // Each link's own entry was rewritten; none was added to hold it.
      expect(window.history.length).toBe(entries + 2);
    });
  }

  it("uses the newest link, on an empty form", async () => {
    const sent = teamServer(null);
    await open(`#/reset/${TOKEN}`);
    const type = (text: string) =>
      act(() => {
        for (const input of host.querySelectorAll("input")) {
          Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(input, text);
          input.dispatchEvent(new Event("input", { bubbles: true }));
        }
      });
    type("typed for the old link");
    await paste(`#/reset/${OTHER}`);
    expect(host.querySelector("input")!.value).toBe("");
    type("a good new password");
    await act(async () => host.querySelector("form")!.requestSubmit());
    await settle();
    expect(sent).toEqual([{ path: "/api/auth/reset", body: { token: OTHER, password: "a good new password" } }]);
    expect(host.textContent).toContain("The workspace");
  });

  it("lets a signed-in person go back without using the link", async () => {
    const sent = teamServer(DINA);
    await open(`#/join/${TOKEN}`);
    expect(host.textContent).toContain("Join DIT");
    expect(window.location.href).not.toContain(TOKEN);
    act(() => [...host.querySelectorAll("button")].find((b) => b.textContent === "Back to DIT")!.click());
    expect(host.textContent).toContain("The workspace");
    expect(sent).toEqual([]);
  });

  it("offers no way back to someone who is not signed in", async () => {
    teamServer(null);
    await open(`#/join/${TOKEN}`);
    expect(host.textContent).not.toContain("Back to DIT");
  });

  it("drops a setup link once somebody is signed in, since the server has its first admin", async () => {
    teamServer(DINA);
    await open(`#/setup/${TOKEN}`);
    expect(host.textContent).toContain("The workspace");
    expect(window.location.href).not.toContain(TOKEN);
  });
});
