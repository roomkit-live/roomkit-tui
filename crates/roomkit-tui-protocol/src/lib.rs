//! Host-owned conversations, commands and events for a reusable terminal.
//!
//! This crate performs no I/O and owns no execution loop, provider or tool.
//! Hosts supply capabilities and authoritative state. A terminal projects that
//! state and sends correlated requests; acceptance never implies completion.
//!
//! Every public type is `#[non_exhaustive]`: build structs with their
//! constructors and match enums with a wildcard arm. Each serialized enum that
//! flows to a terminal has an `Unknown` variant (or a neutral default), so an
//! older peer ignores what a newer one adds instead of failing to parse.

mod commands;
mod conversation;
mod event;
mod forms;
mod ids;
mod images;
pub mod limits;
mod measures;
mod panels;
mod permissions;
mod questions;
mod rejection;
mod request;
mod search;
mod sidebar;
mod validity;

pub use commands::{
    AgentProfileSummary, Choice, CommandSpec, InputAction, ModeState, ModelLibraryEntry,
    ProviderProfileSummary, SettingEntry, SettingRole,
};
pub use conversation::{
    Actor, Item, Message, RowPosition, Snapshot, Thinking, ToolCall, ToolState,
};
pub use event::{Event, RunOutcome, RunStopReason};
pub use forms::{FieldKind, FormField, FormSpec, FormValues};
pub use ids::{
    ActorId, CallId, ConversationId, MessageId, OperationId, PermissionId, QuestionId, RequestId,
    RunId,
};
pub use images::{ImageMessage, ImageReference, ImageUpload, MessageImages};
pub use limits::{MAX_IMAGE_BYTES, MAX_IMAGE_PIXELS, MAX_IMAGES};
pub use measures::{ContextUsage, ConversationCost, ModelInfo, TokenUsage};
pub use panels::{BackgroundStatus, PanelDetail, PanelSection, PanelSpec};
pub use permissions::{Decision, Permission, PermissionDecision};
pub use questions::{Question, QuestionAnswer, QuestionItem, QuestionOption};
pub use rejection::{ErrorCode, Rejection};
pub use request::{Command, Request};
pub use search::SearchSpec;
pub use sidebar::{
    MeterColor, MeterSegment, SidebarAction, SidebarContent, SidebarEntry, SidebarSection,
    SidebarSpec, SidebarTone,
};
pub use validity::SnapshotError;
