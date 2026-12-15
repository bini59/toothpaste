pub mod capabilities;
pub mod client;
pub mod error;
pub mod inbox;
pub mod profile;
pub mod sse;
pub mod types;

pub const TP_CORE_VERSION: &str = env!("CARGO_PKG_VERSION");

pub use capabilities::{
    CapabilityReport, CompatibilityStatus, EXPECTED_API_VERSION, EvaluateCapabilitiesOptions,
    OPTIONAL_CAPABILITIES, REQUIRED_CAPABILITIES, SemverParts, compare_versions,
    evaluate_server_capabilities, parse_semver,
};
pub use client::TpClient;
pub use error::CoreError;
pub use inbox::{
    InboxFilter, InboxPriorityFilter, MergedMultiInbox, MultiInboxHub, MultiInboxProfileInput,
    MultiInboxSnapshot, ProfileConnectionStatus, ProfileInboxBadge, ProfileInboxState,
    UnifiedInboxChatItem, UnifiedInboxNotification, UnifiedProfileStatusSummary,
    is_profile_subscribable, merge_multi_profile_inbox, resolve_notification_priority,
    summarize_profile_inbox,
};
pub use profile::{
    ApiClientConfig, ConfigBackend, DEFAULT_KEYRING_SERVICE, FileConfigBackend, FileTokenStore,
    KeyringTokenStore, MemoryConfigBackend, MemoryTokenStore, ProfileColor, ProfileStore,
    ServerProfile, TokenStore, UpsertProfileInput, format_profile_host, is_loopback_url,
    normalize_profile_url,
};
pub use sse::{
    ChatStream, DashboardStream, SseParser, SseStream, parse_chat_event, parse_dashboard_event,
};
pub use types::*;
