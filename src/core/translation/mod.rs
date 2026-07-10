pub mod audit;
pub mod history;
pub mod prompt;
pub mod providers;
pub mod service;
pub mod validation;

pub use audit::{
    TranslationEvent, TranslationEventRepository, TranslationPlatform, TranslationSourceType,
    TranslationValidationStatus,
};
pub use history::{HistoryEntry, Speaker, get_history, get_speakers, push_history, update_speaker};
pub use providers::{ModelSlot, call_translation_with_fallback, call_with_fallback};
pub use service::{TranslationRequest, TranslationResult};
pub use validation::{
    ValidationCode, ValidationError, is_unambiguous_lang, normalize_supported_lang,
};
