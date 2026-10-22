//! The code map (ADR 0025) on the wire.

use serde::Serialize;
use ts_rs::TS;

/// A code root the map screen can open.
#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct CodeRootDto {
    pub id: String,
    /// The linked repository it reads, or `None` for this one.
    pub repo: Option<String>,
    /// The pinned branch or tag, when there is one.
    pub git_ref: Option<String>,
    pub files: usize,
}

/// The roots, after a refresh to HEAD.
#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct CodeRootsDto {
    pub roots: Vec<CodeRootDto>,
    /// Files parsed by the refresh this answer ran.
    pub parsed: usize,
    /// Roots that could not be read, with why.
    pub problems: Vec<String>,
    /// Refresh findings that do not stop the map.
    pub warnings: Vec<String>,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct CodeUnitDto {
    pub path: String,
    pub folder: bool,
    pub files: usize,
    pub generated: usize,
    pub inbound: usize,
    pub outbound: usize,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct CodeUnitEdgeDto {
    pub from: String,
    pub to: String,
    pub imports: usize,
}

/// One folder of a root, drawn.
#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct CodeOverviewDto {
    pub root: String,
    pub folder: String,
    pub units: Vec<CodeUnitDto>,
    pub edges: Vec<CodeUnitEdgeDto>,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct CodeNeighbourDto {
    pub path: String,
    pub generated: bool,
    pub users: usize,
    pub names: Vec<String>,
    pub via: Option<String>,
}

/// One file in focus, with both of its sides.
#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct CodeNeighbourhoodDto {
    pub root: String,
    pub path: String,
    pub generated: bool,
    pub defines: Vec<String>,
    pub users: Vec<CodeNeighbourDto>,
    pub uses: Vec<CodeNeighbourDto>,
    pub external: Vec<String>,
    pub api_calls: Vec<CodeApiCallDto>,
}

/// One API path a file calls, and the operations it reaches.
#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct CodeApiCallDto {
    pub line: u32,
    /// With the constants it is built from put back in.
    pub path: String,
    /// Empty for an orphan: no registered spec describes it.
    pub operations: Vec<CodeApiOperationDto>,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct CodeApiOperationDto {
    pub spec: String,
    pub operation_id: String,
    pub method: String,
    pub path: String,
    /// Environments where a scenario exercising it holds a fresh proof.
    pub proven: Vec<String>,
}

pub fn code_overview_dto(o: &dit_core::CodeOverview) -> CodeOverviewDto {
    CodeOverviewDto {
        root: o.root.clone(),
        folder: o.folder.clone(),
        units: o
            .units
            .iter()
            .map(|u| CodeUnitDto {
                path: u.path.clone(),
                folder: u.folder,
                files: u.files,
                generated: u.generated,
                inbound: u.inbound,
                outbound: u.outbound,
            })
            .collect(),
        edges: o
            .edges
            .iter()
            .map(|e| CodeUnitEdgeDto {
                from: e.from.clone(),
                to: e.to.clone(),
                imports: e.imports,
            })
            .collect(),
    }
}

fn code_neighbour_dto(n: &dit_core::CodeNeighbour) -> CodeNeighbourDto {
    CodeNeighbourDto {
        path: n.path.clone(),
        generated: n.generated,
        users: n.users,
        names: n.names.clone(),
        via: n.via.clone(),
    }
}

pub fn code_neighbourhood_dto(n: &dit_core::CodeNeighbourhood) -> CodeNeighbourhoodDto {
    CodeNeighbourhoodDto {
        root: n.root.clone(),
        path: n.path.clone(),
        generated: n.generated,
        defines: n.defines.clone(),
        users: n.users.iter().map(code_neighbour_dto).collect(),
        uses: n.uses.iter().map(code_neighbour_dto).collect(),
        external: n.external.clone(),
        api_calls: n
            .api_calls
            .iter()
            .map(|c| CodeApiCallDto {
                line: c.line,
                path: c.resolved.clone(),
                operations: c
                    .operations
                    .iter()
                    .map(|o| CodeApiOperationDto {
                        spec: o.spec.clone(),
                        operation_id: o.operation_id.clone(),
                        method: o.method.clone(),
                        path: o.path.clone(),
                        proven: o.proven.clone(),
                    })
                    .collect(),
            })
            .collect(),
    }
}

/// One file of the whole-root network.
#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct CodeGraphFileDto {
    pub path: String,
    pub generated: bool,
    /// A test file by the one shared table, so the screen never re-derives
    /// it in the browser.
    pub test: bool,
    /// Files importing it.
    pub users: usize,
}

/// Every file of a root and every import between them. Edges are pairs of
/// indexes into `files`, importer first — the whole network is thousands of
/// edges, and paths repeated in each would multiply the payload.
#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct CodeGraphDto {
    pub root: String,
    pub files: Vec<CodeGraphFileDto>,
    pub edges: Vec<(u32, u32)>,
}

pub fn code_graph_dto(g: &dit_core::CodeGraph) -> CodeGraphDto {
    CodeGraphDto {
        root: g.root.clone(),
        files: g
            .files
            .iter()
            .map(|(path, generated, test, users)| CodeGraphFileDto {
                path: path.clone(),
                generated: *generated,
                test: *test,
                users: *users,
            })
            .collect(),
        edges: g.edges.clone(),
    }
}
