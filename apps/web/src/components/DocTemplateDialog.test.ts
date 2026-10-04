import { describe, expect, it } from "vitest";
import { groupByStage } from "./DocTemplateDialog";
import type { DocTemplateDto } from "../lib/types";

const t = (id: string, folder: string): DocTemplateDto => ({
  id,
  name: id,
  summary: "",
  folder,
  built_in: true,
  overridden: false,
});

describe("a page from a template", () => {
  it("lists the kinds by stage, in lifecycle order, with a workspace's own last", () => {
    const groups = groupByStage([
      t("release-notes", "changelogs"),
      t("prd", "docs/business"),
      t("runbook", "docs/ops"),
      t("fsd", "docs/requirements"),
    ]);
    expect(groups.map((g) => g.label)).toEqual(["Business", "Requirements", "Changes", "This workspace's own"]);
  });
});
