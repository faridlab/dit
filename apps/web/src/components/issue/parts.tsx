// The pieces an issue surface is made of, named in one place because there
// are two surfaces: the side panel that opens over a list, and the full page.
// Both render the same property rows, the same always-on description editor
// and the same activity stream — only the layout around them differs.
//
// Every row emits the class recipes the approved design is written in
// (styles.css, "Workbench recipes"): `.props` / `.k` / `.v` / `.blame`,
// `.desc` / `.md`, `.act-h` / `.seg` / `.tl` / `.ev` / `.composer`. Each
// property change is one PATCH — one commit — and says so in a toast.
//
// Each piece lives in its own file beside this one: `props` (the property
// rows), `description` (title and body), `relations` (ADR 0033: relations
// both ways and the graph around the issue), `activity` (the stream and the
// composer), `menu` (the "…" menu) and `hooks` (what they share).

export { IssueActivity, type ActivityFilter } from "./activity";
export { DescriptionSection, IssueTitle } from "./description";
export { useIssuePool, useKnownLabels, useKnownPeople } from "./hooks";
export { copyText, starWithToast, useMoreMenu } from "./menu";
export { IssueProps } from "./props";
export { IssueRelationsSection } from "./relations";
