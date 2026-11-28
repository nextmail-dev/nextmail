use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum BootstrapStage {
    NeedsDataDirectory,
    DataDirectoryMissing,
    NeedsAccount,
    Ready,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BootstrapStatus {
    pub stage: BootstrapStage,
    pub default_data_dir: PathBuf,
    pub configured_data_dir: Option<PathBuf>,
    pub accounts: Vec<AccountSummary>,
    pub last_selected_account_id: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DataDirectoryValidation {
    pub valid: bool,
    pub can_initialize: bool,
    pub is_existing_dataset: bool,
    pub message_code: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ThemePreference {
    System,
    Light,
    Dark,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum LanguagePreference {
    #[serde(rename = "zh-CN", alias = "zh-cn")]
    ZhCn,
    #[serde(rename = "en-US", alias = "en-us")]
    EnUs,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppearancePreferences {
    #[serde(default)]
    pub style: InterfaceStyle,
    pub theme: ThemePreference,
    pub accent_color: String,
    pub language: LanguagePreference,
}

impl Default for AppearancePreferences {
    fn default() -> Self {
        Self {
            style: InterfaceStyle::Nova,
            theme: ThemePreference::System,
            accent_color: "#2563eb".to_owned(),
            language: LanguagePreference::ZhCn,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum InterfaceStyle {
    #[default]
    Nova,
    Lyra,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
#[serde(rename_all = "camelCase")]
pub struct ReadingPreferences {
    pub auto_load_remote_images: bool,
    pub auto_load_more_messages: bool,
    pub auto_load_more_contacts: bool,
}

impl Default for ReadingPreferences {
    fn default() -> Self {
        Self {
            auto_load_remote_images: false,
            auto_load_more_messages: true,
            auto_load_more_contacts: true,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
#[serde(rename_all = "camelCase")]
pub struct DesktopPreferences {
    pub minimize_to_tray: bool,
    pub ask_before_exit: bool,
    pub auto_check_updates: bool,
}

impl Default for DesktopPreferences {
    fn default() -> Self {
        Self {
            minimize_to_tray: false,
            ask_before_exit: true,
            auto_check_updates: true,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MainCloseAction {
    MinimizeToTray,
    Quit,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct UpdateCheckResult {
    pub available: bool,
    pub current_version: String,
    pub version: Option<String>,
    pub notes: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum NotificationDisplayMode {
    Stacked,
    Replace,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SystemNotificationMode {
    #[default]
    Count,
    Latest,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct NotificationAccountSetting {
    pub account_id: String,
    pub enabled: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct NotificationFolderSetting {
    pub account_id: String,
    pub mailbox_id: String,
    pub enabled: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
#[serde(rename_all = "camelCase")]
pub struct NotificationPreferences {
    pub enabled: bool,
    pub use_system_notifications: bool,
    pub system_notification_mode: SystemNotificationMode,
    pub display_mode: NotificationDisplayMode,
    pub max_stacked: u8,
    pub display_duration_seconds: u16,
    pub accounts: Vec<NotificationAccountSetting>,
    pub folders: Vec<NotificationFolderSetting>,
}

impl Default for NotificationPreferences {
    fn default() -> Self {
        Self {
            enabled: true,
            use_system_notifications: false,
            system_notification_mode: SystemNotificationMode::Count,
            display_mode: NotificationDisplayMode::Stacked,
            max_stacked: 3,
            display_duration_seconds: 5,
            accounts: Vec::new(),
            folders: Vec::new(),
        }
    }
}

impl NotificationPreferences {
    pub fn account_enabled(&self, account_id: &str) -> bool {
        self.accounts
            .iter()
            .find(|setting| setting.account_id == account_id)
            .is_none_or(|setting| setting.enabled)
    }

    pub fn folder_enabled(
        &self,
        account_id: &str,
        mailbox_id: &str,
        default_enabled: bool,
    ) -> bool {
        self.folders
            .iter()
            .find(|setting| setting.account_id == account_id && setting.mailbox_id == mailbox_id)
            .map_or(default_enabled, |setting| setting.enabled)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ConnectionSecurity {
    None,
    StartTls,
    Tls,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ServerConfig {
    pub host: String,
    pub port: u16,
    pub security: ConnectionSecurity,
    pub username: String,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountDraft {
    pub email: String,
    pub display_name: String,
    pub password: String,
    pub incoming: ServerConfig,
    pub outgoing: ServerConfig,
    pub insecure_acknowledged: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AccountConnectionDraft {
    pub email: String,
    pub display_name: String,
    pub incoming: ServerConfig,
    pub outgoing: ServerConfig,
    pub insecure_acknowledged: bool,
}

impl AccountConnectionDraft {
    pub fn with_password(&self, password: String) -> AccountDraft {
        AccountDraft {
            email: self.email.clone(),
            display_name: self.display_name.clone(),
            password,
            incoming: self.incoming.clone(),
            outgoing: self.outgoing.clone(),
            insecure_acknowledged: self.insecure_acknowledged,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveredAccountConfig {
    pub source: String,
    pub incoming: ServerConfig,
    pub outgoing: ServerConfig,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionTestResult {
    pub imap_capabilities: Vec<String>,
    pub smtp_authenticated: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountSummary {
    pub id: String,
    pub email: String,
    pub display_name: String,
    pub last_selected_mailbox_id: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AccountRuntimeState {
    Starting,
    Ready,
    Syncing,
    Offline,
    Retrying,
    ReauthRequired,
    Removing,
    Stopped,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountRuntimeSummary {
    pub account_id: String,
    pub state: AccountRuntimeState,
    pub error_code: Option<String>,
    pub retry_at: Option<i64>,
    pub revision: u64,
}

impl AccountRuntimeSummary {
    pub fn stopped(account_id: impl Into<String>) -> Self {
        Self {
            account_id: account_id.into(),
            state: AccountRuntimeState::Stopped,
            error_code: None,
            retry_at: None,
            revision: 0,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountRemovalImpact {
    pub editing_drafts: u64,
    pub queued_send_jobs: u64,
    pub pending_operations: u64,
    pub can_remove: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BootstrapConfig {
    pub data_dir: PathBuf,
    pub onboarding_completed: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountRecord {
    pub id: String,
    pub data_slot_id: String,
    pub email: String,
    pub display_name: String,
    pub incoming: ServerConfig,
    pub outgoing: ServerConfig,
    pub credential_ref: String,
    pub created_at: i64,
    #[serde(default)]
    pub last_selected_mailbox_id: Option<String>,
}

impl From<&AccountRecord> for AccountSummary {
    fn from(record: &AccountRecord) -> Self {
        Self {
            id: record.id.clone(),
            email: record.email.clone(),
            display_name: record.display_name.clone(),
            last_selected_mailbox_id: record.last_selected_mailbox_id.clone(),
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountsFile {
    #[serde(default)]
    pub revision: u64,
    #[serde(default)]
    pub accounts: Vec<AccountRecord>,
    #[serde(default)]
    pub last_selected_account_id: Option<String>,
    #[serde(default)]
    pub pending_credential_cleanup: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DataDirectoryMarker {
    pub format_version: u32,
    pub dataset_id: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SyncInterval {
    Manual,
    #[default]
    Minutes1,
    Minutes5,
    Minutes10,
}

impl SyncInterval {
    pub fn minutes(&self) -> Option<u64> {
        match self {
            Self::Manual => None,
            Self::Minutes1 => Some(1),
            Self::Minutes5 => Some(5),
            Self::Minutes10 => Some(10),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MailboxRole {
    Inbox,
    Sent,
    Drafts,
    Trash,
    Junk,
    Archive,
    Other,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ContentAvailability {
    Missing,
    Queued,
    Available,
    Failed,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SyncPhase {
    Idle,
    Connecting,
    Folders,
    Summaries,
    Bodies,
    Complete,
    Failed,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncProgress {
    pub account_id: String,
    pub phase: SyncPhase,
    pub completed: u64,
    pub total: u64,
    pub current_mailbox_name: Option<String>,
    #[serde(default)]
    pub active_mailbox_names: Vec<String>,
    pub error_code: Option<String>,
    pub revision: u64,
}

impl SyncProgress {
    pub fn idle(account_id: impl Into<String>) -> Self {
        Self {
            account_id: account_id.into(),
            phase: SyncPhase::Idle,
            completed: 0,
            total: 0,
            current_mailbox_name: None,
            active_mailbox_names: Vec::new(),
            error_code: None,
            revision: 0,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MailboxSummary {
    pub id: String,
    pub account_id: String,
    pub name: String,
    pub delimiter: Option<String>,
    pub role: MailboxRole,
    pub selectable: bool,
    pub total_count: u32,
    pub unread_count: u32,
    pub is_favorite: bool,
    pub revision: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MessageAddress {
    pub name: Option<String>,
    pub email: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AddressPresentation {
    pub contact_id: Option<String>,
    pub name: Option<String>,
    pub header_name: Option<String>,
    pub email: String,
}

impl AddressPresentation {
    pub fn from_header(address: &MessageAddress) -> Self {
        Self {
            contact_id: None,
            name: address.name.clone(),
            header_name: address.name.clone(),
            email: address.email.clone(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ContactDraft {
    pub name: String,
    pub email: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ContactSummary {
    pub id: String,
    pub name: String,
    pub email: String,
    pub revision: u64,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContactListPage {
    pub items: Vec<ContactSummary>,
    pub next_cursor: Option<String>,
    pub total: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContactGroupDraft {
    pub name: String,
    pub contact_ids: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContactGroupSummary {
    pub id: String,
    pub name: String,
    pub member_count: u64,
    pub revision: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContactGroupDetail {
    pub group: ContactGroupSummary,
    pub members: Vec<ContactSummary>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContactSuggestions {
    pub contacts: Vec<ContactSummary>,
    pub groups: Vec<ContactGroupDetail>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ContactRecentMessage {
    pub message_id: String,
    pub mailbox_id: String,
    pub subject: String,
    pub received_at: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContactDetail {
    pub contact: ContactSummary,
    pub recent_messages: Vec<ContactRecentMessage>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct NewMailCandidate {
    pub account_id: String,
    pub mailbox_id: String,
    pub message_id: String,
    pub sender_name: Option<String>,
    pub sender_email: String,
    pub subject: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct NewMailNotification {
    pub id: String,
    pub account_id: String,
    pub account_name: String,
    pub account_email: String,
    pub mailbox_id: String,
    pub message_id: String,
    pub sender_name: Option<String>,
    pub sender_email: String,
    pub subject: String,
}

impl NewMailNotification {
    pub fn candidate(&self) -> NewMailCandidate {
        NewMailCandidate {
            account_id: self.account_id.clone(),
            mailbox_id: self.mailbox_id.clone(),
            message_id: self.message_id.clone(),
            sender_name: self.sender_name.clone(),
            sender_email: self.sender_email.clone(),
            subject: self.subject.clone(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct NotificationNavigationTarget {
    pub account_id: String,
    pub mailbox_id: String,
    pub message_id: Option<String>,
}

pub const MISSING_MESSAGE_PREVIEW: &str = "—";

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MessageListItem {
    pub id: String,
    pub mailbox_id: String,
    pub subject: String,
    pub from: Vec<AddressPresentation>,
    pub received_at: i64,
    pub preview: String,
    pub unread: bool,
    pub flagged: bool,
    pub high_priority: bool,
    pub has_attachments: bool,
    pub body_availability: ContentAvailability,
    pub pending_operation: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PendingOperationKind {
    SetRead,
    SetFlagged,
    Copy,
    Move,
    Delete,
    AppendSent,
    AppendDraft,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PendingOperationStatus {
    Queued,
    Running,
    RetryWait,
    NeedsReconcile,
    Succeeded,
    Failed,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingOperationSummary {
    pub id: String,
    pub account_id: String,
    pub message_id: Option<String>,
    pub kind: PendingOperationKind,
    pub status: PendingOperationStatus,
    pub attempt_count: u32,
    pub error_code: Option<String>,
    pub cleanup_pending: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MessageListPage {
    pub items: Vec<MessageListItem>,
    pub next_cursor: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AttachmentSummary {
    pub id: String,
    pub file_name: String,
    pub content_type: String,
    pub size: u64,
    pub availability: ContentAvailability,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MessageDetail {
    pub id: String,
    pub mailbox_id: String,
    pub subject: String,
    pub from: Vec<AddressPresentation>,
    pub to: Vec<AddressPresentation>,
    pub cc: Vec<AddressPresentation>,
    pub received_at: i64,
    pub plain_text: Option<String>,
    pub safe_html: Option<String>,
    pub body_availability: ContentAvailability,
    pub attachments: Vec<AttachmentSummary>,
    pub remote_images_blocked: bool,
    pub revision: u64,
    pub unread: bool,
    pub flagged: bool,
    pub high_priority: bool,
    pub pending_operation: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountManagementDetail {
    pub id: String,
    pub email: String,
    pub display_name: String,
    pub incoming_host: String,
    pub incoming_port: u16,
    pub security: ConnectionSecurity,
    pub sync_interval: SyncInterval,
    pub download_full_messages: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppAbout {
    pub name: String,
    pub version: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DraftContent {
    pub editor_json: String,
    pub html: String,
    pub plain_text: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DraftRecipientFields {
    pub to: Vec<MessageAddress>,
    pub cc: Vec<MessageAddress>,
    pub bcc: Vec<MessageAddress>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DraftStatus {
    Editing,
    Queued,
    Sent,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MessageComposeAction {
    Reply,
    ReplyAll,
    Forward,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CompositionScene {
    New,
    Reply,
    ReplyAll,
    Forward,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MessageActionSource {
    pub subject: String,
    pub from: Vec<MessageAddress>,
    pub to: Vec<MessageAddress>,
    pub cc: Vec<MessageAddress>,
    pub received_at: i64,
    pub message_id: Option<String>,
    pub references: Vec<String>,
    pub plain_text: String,
    pub safe_html: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ComposedMessageActionDraft {
    pub recipients: DraftRecipientFields,
    pub subject: String,
    pub content: DraftContent,
    pub in_reply_to: Option<String>,
    pub references: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportedDraftSource {
    pub recipients: DraftRecipientFields,
    pub subject: String,
    pub plain_text: String,
    pub safe_html: Option<String>,
}

#[derive(Clone, Debug)]
pub struct ImportedDraftAttachment {
    pub file_name: String,
    pub content_type: String,
    pub bytes: Vec<u8>,
    pub content_id: Option<String>,
}

pub struct ImportedMessage {
    pub source: ImportedDraftSource,
    pub attachments: Vec<ImportedDraftAttachment>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DraftAttachmentSummary {
    pub id: String,
    pub file_name: String,
    pub content_type: String,
    pub size: u64,
    pub content_id: Option<String>,
    pub is_inline: bool,
    pub preview_data_url: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PreparedInlineImage {
    pub file_name: String,
    pub content_type: String,
    pub size: u64,
    pub data_url: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DraftDetail {
    pub id: String,
    pub account_id: String,
    pub status: DraftStatus,
    pub recipients: DraftRecipientFields,
    pub subject: String,
    pub content: DraftContent,
    pub attachments: Vec<DraftAttachmentSummary>,
    pub revision: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DraftListItem {
    pub id: String,
    pub account_id: String,
    pub subject: String,
    pub recipients: Vec<MessageAddress>,
    pub updated_at: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComposerBootstrap {
    pub draft: DraftDetail,
    pub sender: AccountSummary,
    pub templates: Vec<CompositionDefinitionSummary>,
    pub signatures: Vec<CompositionDefinitionSummary>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CompositionDefinitionScope {
    Global,
    Account,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CompositionDefinitionSummary {
    pub id: String,
    pub name: String,
    pub scope: CompositionDefinitionScope,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CompositionSceneRule {
    pub scene: CompositionScene,
    pub template_id: Option<String>,
    pub signature_id: Option<String>,
    pub inherited: bool,
    pub revision: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CompositionSceneRuleDraft {
    pub scene: CompositionScene,
    pub template_id: Option<String>,
    pub signature_id: Option<String>,
    pub inherit: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MailTemplateDraft {
    pub name: String,
    pub subject: String,
    pub recipients: DraftRecipientFields,
    pub content: DraftContent,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MailTemplate {
    pub id: String,
    pub scope: CompositionDefinitionScope,
    pub account_id: Option<String>,
    pub name: String,
    pub subject: String,
    pub recipients: Option<DraftRecipientFields>,
    pub content: DraftContent,
    pub revision: u64,
    pub updated_at: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MailSignatureDraft {
    pub name: String,
    pub content: DraftContent,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MailSignature {
    pub id: String,
    pub scope: CompositionDefinitionScope,
    pub account_id: Option<String>,
    pub name: String,
    pub content: DraftContent,
    pub revision: u64,
    pub updated_at: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SignaturePreferences {
    pub default_signature_id: Option<String>,
    pub auto_insert: bool,
    pub inherited: bool,
    pub revision: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SignaturePreferencesDraft {
    pub default_signature_id: Option<String>,
    pub auto_insert: bool,
    pub inherit: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RenderedMailTemplate {
    pub id: String,
    pub subject: String,
    pub recipients: Option<DraftRecipientFields>,
    pub content: DraftContent,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RenderedMailSignature {
    pub id: String,
    pub content: DraftContent,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SendJobStatus {
    Queued,
    Sending,
    Sent,
    Failed,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SendJobSummary {
    pub id: String,
    pub draft_id: String,
    pub account_id: String,
    pub status: SendJobStatus,
    pub attempt_count: u32,
    pub error_code: Option<String>,
    pub revision: u64,
}

#[cfg(test)]
mod tests {
    use super::{
        AppearancePreferences, LanguagePreference, NotificationFolderSetting,
        NotificationPreferences, SyncInterval, ThemePreference,
    };

    #[test]
    fn appearance_preferences_default_to_system() {
        assert_eq!(
            AppearancePreferences::default().theme,
            ThemePreference::System
        );
    }

    #[test]
    fn interface_style_defaults_for_old_preferences_and_round_trips() {
        let old = r##"{"theme":"dark","accentColor":"#2563eb","language":"en-US"}"##;
        let mut preferences: AppearancePreferences = serde_json::from_str(old).unwrap();
        assert_eq!(preferences.style, super::InterfaceStyle::Nova);
        assert_eq!(preferences.theme, ThemePreference::Dark);
        preferences.style = super::InterfaceStyle::Lyra;
        let saved = serde_json::to_string(&preferences).unwrap();
        let restored: AppearancePreferences = serde_json::from_str(&saved).unwrap();
        assert_eq!(restored.style, super::InterfaceStyle::Lyra);
        assert!(serde_json::from_str::<AppearancePreferences>(
            &old.replace("\"theme\"", "\"style\":\"unknown\",\"theme\"")
        )
        .is_err());
    }

    #[test]
    fn uses_bcp_47_tags_and_accepts_legacy_lowercase_values() {
        assert_eq!(
            serde_json::to_string(&LanguagePreference::EnUs).unwrap(),
            "\"en-US\""
        );
        assert_eq!(
            serde_json::from_str::<LanguagePreference>("\"zh-cn\"").unwrap(),
            LanguagePreference::ZhCn
        );
    }

    #[test]
    fn sync_interval_uses_stable_ipc_values() {
        assert_eq!(
            serde_json::to_string(&SyncInterval::Minutes1).unwrap(),
            "\"minutes1\""
        );
        assert_eq!(
            serde_json::from_str::<SyncInterval>("\"minutes10\"").unwrap(),
            SyncInterval::Minutes10
        );
    }

    #[test]
    fn notification_preferences_use_account_and_folder_overrides() {
        let mut preferences = NotificationPreferences::default();
        assert!(preferences.enabled);
        assert!(preferences.account_enabled("account"));
        assert!(preferences.folder_enabled("account", "inbox", true));
        assert!(!preferences.folder_enabled("account", "archive", false));
        preferences.folders.push(NotificationFolderSetting {
            account_id: "account".to_owned(),
            mailbox_id: "archive".to_owned(),
            enabled: true,
        });
        assert!(preferences.folder_enabled("account", "archive", false));
        assert!(!preferences.folder_enabled("other", "archive", false));
    }

    #[test]
    fn old_notification_preferences_keep_custom_delivery_and_default_to_count() {
        let preferences: NotificationPreferences =
            serde_json::from_str(r#"{"enabled":true}"#).unwrap();
        assert!(!preferences.use_system_notifications);
        assert_eq!(
            preferences.system_notification_mode,
            super::SystemNotificationMode::Count
        );
        let mut updated = preferences;
        updated.use_system_notifications = true;
        updated.system_notification_mode = super::SystemNotificationMode::Latest;
        let saved = serde_json::to_string(&updated).unwrap();
        assert_eq!(
            serde_json::from_str::<NotificationPreferences>(&saved).unwrap(),
            updated
        );
    }
}
