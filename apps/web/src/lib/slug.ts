// Names derived from words. `slugify` is the server's rule
// (`dit_model::slugify`) — the browser previews the file name the server
// will choose, so the two must agree character for character.

/** Lowercase ASCII letters and digits kept, each run of anything else one
 *  dash, at most `max` characters, never starting or ending in a dash.
 *  Empty when the text has no letters or digits. */
export function slugify(text: string, max: number): string {
  let out = "";
  for (const c of text) {
    if (out.length >= max) break;
    if (/^[A-Za-z0-9]$/.test(c)) {
      out += c.toLowerCase();
    } else if (out !== "" && !out.endsWith("-")) {
      out += "-";
    }
  }
  return out.replace(/-+$/, "");
}

/** A doc page's file name from its title — the rule `dit docs new` applies. */
export function slugForTitle(title: string): string {
  return slugify(title, 80);
}

/** A name typed into the docs tree, as one path segment. Looser than
 *  `slugify`: the server's `DocPath` also accepts dots and underscores, so a
 *  typed `api_v2.notes` keeps them. */
export function pathSegment(input: string): string {
  return input
    .trim()
    .replace(/\.md$/, "")
    .replace(/[^\w.-]+/g, "-")
    .replace(/^-+|-+$/g, "")
    .toLowerCase();
}
