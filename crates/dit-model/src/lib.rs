//! Pure domain types — no I/O. This crate must compile to wasm32 and behave
//! identically everywhere, so it never touches the filesystem, the clock, or
//! randomness. Values are built through validating constructors (parse, don't
//! validate): once a value exists, it is guaranteed well-formed.
//!
//! ## Why there is no `ulid` dependency
//!
//! `ulid`'s serde support requires its `std` feature; `std` pulls in `rand`
//! via `getrandom`, and `getrandom` does not compile for
//! `wasm32-unknown-unknown` without an explicit backend. Owning ~60 lines of
//! Crockford base32 is cheaper than the workaround. Consequently there is no
//! `IssueId::new()` here: minting an ID needs entropy, and entropy is I/O —
//! generation lives in `dit-store`. The same reasoning keeps `now()` out of
//! this crate: adapters inject the clock.

mod ai_context;
mod attachment;
mod code;
mod comment;
mod config;
mod doc;
mod events;
mod flowshape;
mod ids;
mod issue;
mod layout;
mod link;
mod morse;
mod openapi;
mod readiness;
mod release;
mod status;
mod time;
mod workflow;

pub use ai_context::{
    disturbs_a_line, AiContext, AiContextDraft, AiContextProblem, AiContextRead, AiField,
    AiProblemKind, AI_CONTEXT_KEY, AI_CONTEXT_VERSION, AI_MAX_BYTES, AI_MAX_ITEMS, AI_MAX_POINTERS,
    AI_POINTER_BYTES, AI_TEXT_CHARS,
};
pub use attachment::{
    attachment_file_name, check_attachment_bytes, doc_attachment_dir, AttachmentError,
    AttachmentPath, ImageKind, MAX_ATTACHMENT_BYTES,
};
pub use code::{
    api_fit, api_segments, glob_match, is_generated_dart, is_test_path, path_shaped, ApiFit,
    ApiSegment, CodeCall, CodeConst, CodeImport, CodeLang, CodeMap, CodeRelation, CodeRoute,
    CodeString, CodeSymbol, FileFacts, MapEntry, MapPath, RelationKind, SymbolKind,
};
pub use comment::{Author, Comment};
pub use config::{CodeRoot, Config, Numbering, RepoLink, SpecEntry, SCHEMA_MAX};
pub use doc::{DocEntry, DocPath, DocPathError, DOC_ROOTS};
pub use events::{ChangeSummary, DayCount, EventSource, FieldEvent, StoredFieldEvent};
pub use flowshape::{
    phase_of_label, phases_of, FlowArrowLabel, FlowGroup, FlowPhase, FlowShape, PHASE_LABEL_PREFIX,
};
pub use ids::{slugify, IdError, IssueId, Seq, ShortRef, Slug};
pub use issue::{ClearableField, FieldPatch, Issue, IssueDraft, IssueKind, Priority};
pub use layout::{
    generated_index_paths, is_comment, is_generated_index, is_issue_body, is_release_file,
    looks_like_issue_body, release_version_from_path, DataLayout, CACHE_DIR, CONTENT_ROOTS,
    GENERATED_INDEX_MARKER, ISSUE_BODY_FILE, LEGACY_ISSUE_BODY_FILE, RELEASES_DIR, RELEASE_FILE,
};
pub use link::{DependencyKind, LinkSource};
pub use morse::{
    is_media_type, morse_file_path_problem, path_params, variables_in, Capture, Expect, ExpectRule,
    InlineRequest, JsonCheck, MorseScenario, MorseStep, MorseValue, MultipartPart, OperationRef,
    PartContent, Proof, RawContent, RequestBody, Selector, SpecPin, StepTarget, SuspectedSecret,
    UnboundVariable, VAR_CLOSE, VAR_OPEN,
};
pub use openapi::{OpenApiSpec, SpecField, SpecOperation, SpecParam, SpecServer};
pub use readiness::{
    apply_proof, blocker_state, claim_liveness, readiness, BlockerState, ClaimLiveness, Readiness,
};
pub use release::{
    validate_release_version, Release, ReleasePatch, ReleaseStatus, ReleaseVersionError,
};
pub use status::StatusCategory;
pub use time::{format_rfc3339, parse_rfc3339, validate_date, TimeError};
pub use workflow::{
    resolve_status, Coordination, DerivedRule, DerivedSignal, DerivedStatusSignal, Gate, Lane,
    ProofMode, ReadinessConfig, Transition, Workflow, WorkflowError, WorkflowStatus,
};
