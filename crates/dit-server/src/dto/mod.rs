//! The wire types. These are a projection of the domain types, not a
//! mirror of them: the browser gets display-ready shapes (rendered bodies,
//! lowercase enum names) so the frontend never re-implements model rules.
//! Field names follow the glossary — `short_ref`, `assignees`, `seq` — so
//! a wire change and a docs change never happen in separate universes.
//!
//! One file per area, the same areas as `routes/`; each holds its wire types
//! and the functions that map domain values into them. All of them are
//! re-exported here, so a type is always `dto::Name` whichever file it is in.

use serde::{Deserialize, Deserializer};

mod activity;
mod code;
mod docs;
mod flow;
mod issues;
mod morse;
mod relations;
mod releases;
mod workspace;

pub use activity::*;
pub use code::*;
pub use docs::*;
pub use flow::*;
pub use issues::*;
pub use morse::*;
pub use relations::*;
pub use releases::*;
pub use workspace::*;

/// Three states for a clearable field: the key absent from the JSON means
/// "untouched" (`None`), an explicit `null` means "clear" (`Some(None)`), a
/// value means "set". Serde's default `Option` treats absent and `null` the
/// same, so the outer layer is reconstructed here.
pub(crate) fn double_option<'de, T, D>(de: D) -> Result<Option<Option<T>>, D::Error>
where
    T: Deserialize<'de>,
    D: Deserializer<'de>,
{
    Option::<T>::deserialize(de).map(Some)
}

// Every DTO derives TS and exports a .ts file into the web app (the target
// directory is pinned in the repo's .cargo/config.toml). The generated
// files are committed, and CI regenerates + diffs them, so a wire change
// can never quietly leave the client behind — the drift is a red build,
// not a runtime surprise.

//
// A step on the wire, in the fence's own vocabulary. Values are text; a body
// is JSON text, as the Body tab holds it. Nothing here can name a host: the
// method and path come from the spec, the base URL from the spec or this
// machine, never from what the page sends.
