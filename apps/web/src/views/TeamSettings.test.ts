import { describe, expect, it } from "vitest";
import { syncWords } from "./TeamSettings";

const sync = (state: string, needs_attention: boolean, detail = "") => ({ state, needs_attention, detail, at: 0 });

describe("syncWords", () => {
  it("shows the plain sentence of a refused sync and keeps git's words out of it", () => {
    const words = syncWords(
      sync("cannot sync", true, "the forge's host key changed — compare it\n`git fetch origin main` failed:\n@@@@"),
    );
    expect(words).toBe("the forge's host key changed — compare it");
  });

  it("says a passing failure passes by itself, and never names git's machinery", () => {
    expect(syncWords(sync("offline", false, "`git fetch` failed"))).toContain("trying again by itself");
    for (const state of ["cannot sync", "dirty tree", "needs a human", "held", "set aside", "failed"]) {
      expect(syncWords(sync(state, true))).not.toMatch(/commit|rebase|conflict|dirty/i);
    }
    expect(syncWords(sync("synced", false))).toBe("In sync");
  });
});
